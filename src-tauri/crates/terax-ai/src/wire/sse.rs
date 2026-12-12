use super::WireError;

const MAX_EVENT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Default)]
pub struct Sse {
    line: Vec<u8>,
    data: String,
    event: String,
    has_data: bool,
    after_cr: bool,
    saw_first_line: bool,
}

pub struct Frame {
    pub event: String,
    pub data: String,
}

impl Sse {
    pub fn byte(&mut self, byte: u8) -> Result<Option<Frame>, WireError> {
        let after_cr = std::mem::replace(&mut self.after_cr, byte == b'\r');
        match byte {
            b'\n' if after_cr => Ok(None),
            b'\r' | b'\n' => self.end_line(),
            _ if self.line.len() + self.data.len() + self.event.len() >= MAX_EVENT_BYTES => Err(
                WireError("Provider stream frame exceeds its size limit".into()),
            ),
            _ => {
                self.line.push(byte);
                Ok(None)
            }
        }
    }

    pub fn at_boundary(&self) -> bool {
        self.line.is_empty() && !self.has_data && self.event.is_empty()
    }

    fn end_line(&mut self) -> Result<Option<Frame>, WireError> {
        let line = std::str::from_utf8(&self.line)
            .map_err(|_| WireError("Provider stream contains invalid UTF-8".into()))?;
        let line = if std::mem::replace(&mut self.saw_first_line, true) {
            line
        } else {
            line.trim_start_matches('\u{feff}')
        };
        let frame = match line.split_once(':').unwrap_or((line, "")) {
            ("", "") if line.is_empty() => {
                let event = std::mem::take(&mut self.event);
                if std::mem::take(&mut self.has_data) {
                    Some(Frame {
                        event,
                        data: std::mem::take(&mut self.data),
                    })
                } else {
                    None
                }
            }
            ("data", data) => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.has_data = true;
                self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
                None
            }
            ("event", event) => {
                self.event = event.strip_prefix(' ').unwrap_or(event).into();
                None
            }
            _ => None,
        };
        self.line.clear();
        Ok(frame)
    }
}
