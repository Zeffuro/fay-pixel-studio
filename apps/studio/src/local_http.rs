use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::io;

pub(crate) fn token() -> io::Result<String> {
    let mut random = [0; 27];
    getrandom::fill(&mut random).map_err(|_| io::Error::other("No system random source"))?;
    Ok(URL_SAFE_NO_PAD.encode(random))
}

pub(crate) fn single_header<'a>(headers: &[httparse::Header<'a>], name: &str) -> Option<&'a [u8]> {
    let mut values = headers.iter().filter(|h| h.name.eq_ignore_ascii_case(name));
    let first = values.next()?;
    values.next().is_none().then_some(first.value)
}

pub(crate) fn valid_get(request: &httparse::Request<'_, '_>, host: &str) -> bool {
    request.method == Some("GET")
        && single_header(request.headers, "host") == Some(host.as_bytes())
        && !request.headers.iter().any(|h| {
            h.name.eq_ignore_ascii_case("transfer-encoding")
                || h.name.eq_ignore_ascii_case("content-length") && h.value != b"0"
        })
}
