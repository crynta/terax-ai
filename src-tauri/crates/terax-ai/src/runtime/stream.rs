use super::{Event, EventSink, Journal, control::cancellable};
use crate::wire::{self, Decoder, HttpRequest, ModelTarget, StepRequest, WireEvent};
use bytes::Bytes;
use futures_util::{StreamExt, future::BoxFuture, stream::BoxStream};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    sync::watch,
    time::{self, Instant},
};

#[derive(Debug)]
pub struct RequestError {
    pub message: String,
    pub retryable: bool,
    pub previous_response_missing: bool,
}
pub type Body = BoxStream<'static, Result<Bytes, String>>;

pub trait Transport: Send + Sync {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<Body, RequestError>>;
}

pub(super) struct Step {
    pub parts: Vec<Value>,
    pub reason: String,
    pub response_id: Option<String>,
    pub usage: Option<Value>,
}
pub(super) struct Incomplete {
    pub error: String,
    pub parts: Vec<Value>,
}

const QUIET: Duration = Duration::from_secs(1);
const MAX_WAIT: Duration = Duration::from_secs(4);
const MIN_INTERVAL: Duration = Duration::from_secs(2);

pub(super) struct Checkpoint<'a> {
    journal: &'a dyn Journal,
    tail: &'a [Value],
    id: &'a str,
    first_pending: Option<Instant>,
    last_saved: &'a mut Option<Instant>,
    due: Option<Instant>,
}

impl<'a> Checkpoint<'a> {
    pub(super) fn new(
        journal: &'a dyn Journal,
        tail: &'a [Value],
        id: &'a str,
        last_saved: &'a mut Option<Instant>,
    ) -> Self {
        Self {
            journal,
            tail,
            id,
            first_pending: None,
            last_saved,
            due: None,
        }
    }

    fn changed(&mut self, now: Instant) {
        let deadline = *self.first_pending.get_or_insert(now) + MAX_WAIT;
        let spacing = self.last_saved.map_or(now, |last| last + MIN_INTERVAL);
        self.due = Some((now + QUIET).min(deadline).max(spacing).min(deadline));
    }

    async fn save(&mut self, decoder: &Decoder, usage: Option<&Value>) -> Result<(), String> {
        let partial = json!({
            "role": "assistant",
            "id": self.id,
            "parts": decoder.snapshot_parts(),
            "metadata": {"usage": usage},
        });
        let result = self.journal.save_checkpoint(self.tail, partial).await;
        let now = Instant::now();
        if result.is_ok() {
            self.first_pending = None;
            self.due = None;
            *self.last_saved = Some(now);
        } else {
            self.first_pending = Some(now);
            self.due = Some(now + MIN_INTERVAL);
        }
        result
    }
}

pub(super) async fn stream_step(
    http: &dyn Transport,
    target: &ModelTarget,
    key: Option<&str>,
    request: &StepRequest<'_>,
    sink: &dyn EventSink,
    cancel: &mut watch::Receiver<bool>,
    mut checkpoint: Option<Checkpoint<'_>>,
) -> Result<Step, Incomplete> {
    let mut decoder = Decoder::for_target(target);
    let result: Result<_,String> = async {
        let mut request = *request;
        'attempts: for attempt in 0..3 {
            let mut body = loop {
                let encoded = wire::encode(target, key, &request).map_err(|e| e.to_string())?;
                match cancellable(cancel, http.send(encoded)).await? {
                    Ok(body) => break body,
                    Err(e) if e.previous_response_missing && request.previous_response_id.is_some() => {
                        request.previous_response_id = None;
                    }
                    Err(e) if e.retryable && attempt < 2 => {
                        backoff(cancel, attempt).await?;
                        continue 'attempts;
                    }
                    Err(e) => return Err(e.message),
                }
            };
            let mut delivered = false;
            let mut usage = None;
            loop {
                let due = checkpoint.as_ref().and_then(|checkpoint| checkpoint.due);
                let next = tokio::select! {
                    biased;
                    _ = async { let _ = cancel.wait_for(|value| *value).await; } => return Err("turn cancelled".into()),
                    _ = async { time::sleep_until(due.expect("checkpoint deadline")).await }, if due.is_some() => {
                        if let Some(checkpoint) = checkpoint.as_mut() {
                            match checkpoint.save(&decoder, usage.as_ref()).await {
                                Ok(()) => sink.publish(Event::CheckpointSaved),
                                Err(error) => sink.publish(Event::CheckpointFailed(&error)),
                            }
                        }
                        continue;
                    }
                    next = body.next() => next,
                };
                let events = match next {
                    Some(Ok(bytes)) => {
                        if bytes.is_empty() { continue; }
                        delivered = true;
                        decoder.push(&bytes)
                    }
                    Some(Err(_)) | None if !delivered && attempt < 2 => {
                        backoff(cancel,attempt).await?;
                        break;
                    }
                    Some(Err(e)) => return Err(e),
                    None => {
                        let events = decoder.finish();
                        if events.is_empty() { return Err("provider stream ended without a finish event".into()); }
                        events
                    }
                };
                let changed = checkpoint.is_some() && events.iter().any(|event| !matches!(event, WireEvent::Finish { .. } | WireEvent::Error(_)));
                for event in events {
                    sink.publish(Event::Wire(&event));
                    match event {
                        WireEvent::Finish { reason, response_id } => return Ok((reason,response_id,usage)),
                        WireEvent::Error(e) => return Err(e),
                        WireEvent::Usage(u) => usage = Some(serde_json::to_value(u).map_err(|e| e.to_string())?),
                        _ => {}
                    }
                }
                if changed && !decoder.assistant_parts().is_empty()
                    && let Some(checkpoint) = checkpoint.as_mut()
                {
                    checkpoint.changed(Instant::now());
                }
            }
        }
        Err("provider retries exhausted".into())
    }.await;
    let parts = decoder.snapshot_parts();
    match result {
        Ok((reason, response_id, usage)) => Ok(Step {
            parts,
            reason,
            response_id,
            usage,
        }),
        Err(error) => Err(Incomplete { error, parts }),
    }
}

async fn backoff(cancel: &mut watch::Receiver<bool>, attempt: u32) -> Result<(), String> {
    cancellable(
        cancel,
        tokio::time::sleep(Duration::from_secs(2 << attempt)),
    )
    .await
}

#[cfg(test)]
#[path = "tests/checkpoint.rs"]
mod tests;
