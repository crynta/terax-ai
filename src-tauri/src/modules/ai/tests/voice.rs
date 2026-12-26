use super::*;

#[test]
fn local_endpoint_accepts_only_loopback_and_preserves_prefixes() {
    assert_eq!(
        whisper_endpoint("http://localhost:8080/speech/").unwrap(),
        "http://localhost:8080/speech/inference"
    );
    assert_eq!(
        whisper_endpoint("http://[::1]:8080").unwrap(),
        "http://[::1]:8080/inference"
    );
    assert!(whisper_endpoint("http://127.0.0.9:8080").is_ok());
    for denied in [
        "http://192.168.1.2:8080",
        "https://example.com",
        "http://localhost.example.com",
        "http://localhost@public.net",
        "http://secret@localhost",
        "file:///tmp/voice",
        "http://localhost?dest=https://example.com",
    ] {
        assert!(whisper_endpoint(denied).is_err(), "{denied}");
    }
}

#[test]
fn audio_and_multipart_fields_are_bounded_before_upload() {
    assert!(decode_audio("").is_err());
    assert!(decode_audio("not base64!").is_err());
    assert!(decode_audio(&STANDARD.encode(vec![0; MAX_AUDIO_BYTES + 1])).is_err());
    let audio = decode_audio("AQID").unwrap();
    assert_eq!(audio, [1, 2, 3]);
    assert!(audio_format("audio/webm", true).is_err());
    assert_eq!(audio_format("audio/mp4", false).unwrap().0, "audio.m4a");
    let body = multipart("test", "audio.wav", "audio/wav", Some("whisper-1"), &audio);
    assert_eq!(
        body,
        b"--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n\x01\x02\x03\r\n--test\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-1\r\n--test\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\ntext\r\n--test--\r\n"
    );
    assert_eq!(key_account(SttProvider::Openai), Some("openai-api-key"));
    assert_eq!(key_account(SttProvider::Groq), Some("groq-api-key"));
    assert_eq!(key_account(SttProvider::Whispercpp), None);
    assert_eq!(key_account(SttProvider::Apple), None);
}

#[test]
fn a_mac_listens_only_when_the_chosen_service_has_no_key() {
    let here = || Ok(());
    let not_here = || Err("no".to_string());
    let who = |chosen, has_key, device: fn() -> Result<(), String>| {
        let status = listener(chosen, has_key, device);
        (status.provider, status.problem.is_some())
    };
    use SttProvider::{Apple, Groq, Openai, Whispercpp};
    assert_eq!(who(Openai, true, here), (Openai, false));
    assert_eq!(who(Openai, false, here), (Apple, false));
    assert_eq!(who(Groq, false, not_here), (Groq, true));
    assert_eq!(who(Whispercpp, false, here), (Whispercpp, false));
    assert_eq!(who(Apple, false, not_here), (Apple, true));
}

#[test]
fn only_plain_mono_recordings_are_read_as_samples() {
    let mut wav = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    wav.extend(16_000u32.to_le_bytes());
    wav.extend(32_000u32.to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data\x04\0\0\0\x01\0\xff\xff");
    assert_eq!(pcm(&wav).unwrap(), (16_000, vec![1, -1]));
    wav[22] = 2;
    assert!(pcm(&wav).is_err());
    assert!(pcm(b"RIFF").is_err());
}

#[tokio::test]
async fn local_upload_does_not_follow_a_redirect() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        assert!(request.starts_with(b"POST /inference HTTP/1.1\r\n"));
        let mut audio = [0; 5];
        stream.read_exact(&mut audio).unwrap();
        assert_eq!(&audio, b"audio");
        write!(
            stream,
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{address}/redirect\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ).unwrap();
        server.set_nonblocking(true).unwrap();
        server
    });
    let url = whisper_endpoint(&format!("http://{address}")).unwrap();
    let error = net::voice_request(
        &url,
        true,
        HashMap::new(),
        bytes::Bytes::from_static(b"audio"),
        Duration::from_secs(3),
    )
    .await
    .unwrap_err();
    assert!(error.contains("307"));
    assert_eq!(
        worker.join().unwrap().accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
