use std::{collections::HashMap, path::Path, time::SystemTime};

use aws_credential_types::Credentials;
use aws_runtime::env_config::{
    file::{EnvConfigFileKind, EnvConfigFiles},
    section::EnvConfigSections,
    source,
};
use aws_sigv4::{
    http_request::{sign, SignableBody, SignableRequest, SigningSettings},
    sign::v4,
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use terax_ai::wire::{BedrockProfile, HttpRequest};

use super::{permanent, RequestError};

pub(super) fn validate(request: &HttpRequest) -> Result<(), RequestError> {
    let aws = request
        .bedrock
        .as_ref()
        .ok_or_else(|| permanent("Missing Bedrock profile".into()))?;
    let base = aws.base_url().map_err(|error| permanent(error.0))?;
    if request.url != format!("{base}/chat/completions")
        || request.allow_private
        || request.headers.len() != 2
        || request.headers.get("content-type").map(String::as_str) != Some("application/json")
        || request.headers.get("accept").map(String::as_str) != Some("text/event-stream")
    {
        return Err(permanent("Invalid Bedrock request".into()));
    }
    Ok(())
}

async fn read(path: &Path) -> Result<String, RequestError> {
    match tokio::fs::read_to_string(path).await {
        Ok(contents) => Ok(contents),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(_) => Err(permanent("Could not read AWS profile files".into())),
    }
}

async fn credentials(dir: &Path, name: &str) -> Result<Credentials, RequestError> {
    let files = EnvConfigFiles::builder()
        .with_contents(EnvConfigFileKind::Config, read(&dir.join("config")).await?)
        .with_contents(
            EnvConfigFileKind::Credentials,
            read(&dir.join("credentials")).await?,
        )
        .build();
    let invalid = || permanent("Could not parse AWS profile files".into());
    let source = source::load(&HashMap::new().into(), &Default::default(), &files)
        .await
        .map_err(|_| invalid())?;
    let profiles = EnvConfigSections::parse(source).map_err(|_| invalid())?;
    let profile = profiles.get_profile(name).ok_or_else(|| {
        permanent("AWS profile not found in ~/.aws/config or ~/.aws/credentials".into())
    })?;
    if [
        "role_arn",
        "source_profile",
        "credential_source",
        "web_identity_token_file",
        "credential_process",
        "sso_session",
        "sso_start_url",
        "login_session",
    ]
    .iter()
    .any(|key| profile.get(key).is_some())
    {
        return Err(permanent("Bedrock requires profile keys. Roles, SSO, login and credential processes are unsupported.".into()));
    }
    let key = |field| {
        profile
            .get(field)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| permanent("The AWS profile needs an access key and secret key".into()))
    };
    Ok(Credentials::new(
        key("aws_access_key_id")?,
        key("aws_secret_access_key")?,
        profile
            .get("aws_session_token")
            .filter(|v| !v.is_empty())
            .map(str::to_owned),
        None,
        "profile",
    ))
}

pub(super) async fn headers(
    aws: &BedrockProfile,
    url: &str,
    body: &[u8],
) -> Result<HeaderMap, RequestError> {
    let home = dirs::home_dir()
        .filter(|path| path.is_absolute())
        .ok_or_else(|| permanent("Could not find the AWS profile directory".into()))?;
    let keys = credentials(&home.join(".aws"), &aws.profile).await?;
    signed_headers(keys, &aws.region, url, body, SystemTime::now())
}

fn signed_headers(
    keys: Credentials,
    region: &str,
    url: &str,
    body: &[u8],
    now: SystemTime,
) -> Result<HeaderMap, RequestError> {
    let failed = || permanent("Could not sign the Bedrock request".into());
    let identity = keys.into();
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(region)
        .name("bedrock")
        .time(now)
        .settings(SigningSettings::default())
        .build()
        .map_err(|_| failed())?
        .into();
    let request = SignableRequest::new(
        "POST",
        url,
        std::iter::once(("content-type", "application/json")),
        SignableBody::Bytes(body),
    )
    .map_err(|_| failed())?;
    let signature = sign(request, &params).map_err(|_| failed())?;
    let mut headers = HeaderMap::new();
    for (name, value) in signature.output().headers() {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| failed())?;
        let mut header = HeaderValue::from_str(value).map_err(|_| failed())?;
        header.set_sensitive(true);
        headers.insert(name, header);
    }
    Ok(headers)
}

#[cfg(test)]
#[path = "tests/bedrock.rs"]
mod tests;
