//! Minimal blocking HTTPS client on WinHTTP, part of Windows. It uses the certificates and
//! the proxy settings of Windows, and keeps idle connections open for the next request.

use super::wide;
use std::ffi::c_void;
use std::fmt;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

/// WinHTTP handle, closed when dropped.
struct Handle(*mut c_void);

impl Handle {
    /// Takes ownership of a handle just returned by WinHTTP, or reads why there is none.
    fn new(raw: *mut c_void) -> Result<Self, Error> {
        if raw.is_null() {
            Err(last_error())
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

#[derive(Debug, PartialEq)]
pub enum Error {
    /// A header holds a character that is not allowed there. Nothing was sent.
    InvalidHeader,
    /// The answer is longer than `MAX_BODY`.
    TooLong,
    /// WinHTTP or system error code.
    Network(u32),
}

/// Messages in English: those of Windows are in the language of the system.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let reason = match *self {
            Self::InvalidHeader => return f.write_str("Invalid character in the request"),
            Self::TooLong => "the answer is too long",
            Self::Network(ERROR_WINHTTP_NAME_NOT_RESOLVED | ERROR_WINHTTP_CANNOT_CONNECT) => {
                "the server cannot be reached"
            }
            Self::Network(ERROR_WINHTTP_TIMEOUT) => "no answer in time",
            Self::Network(ERROR_WINHTTP_CONNECTION_ERROR) => "the connection was lost",
            Self::Network(ERROR_WINHTTP_SECURE_FAILURE) => "the connection is not secure",
            Self::Network(code) => return write!(f, "Network error {code}"),
        };
        write!(f, "Network error: {reason}")
    }
}

fn last_error() -> Error {
    Error::Network(unsafe { GetLastError() })
}

/// Turns the BOOL returned by a WinHTTP function into a result.
fn check(ok: i32) -> Result<(), Error> {
    if ok == 0 { Err(last_error()) } else { Ok(()) }
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Header lines as WinHTTP takes them. A line break in a value would add another header.
fn header_lines(headers: &[(&str, &str)]) -> Result<String, Error> {
    let mut lines = String::new();
    for (name, value) in headers {
        if !value.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            return Err(Error::InvalidHeader);
        }
        lines.push_str(&format!("{name}: {value}\r\n"));
    }
    Ok(lines)
}

pub struct Client {
    session: Handle,
}

impl Client {
    pub fn new(user_agent: &str) -> Result<Self, Error> {
        let agent = wide(user_agent);
        let session = Handle::new(unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        })?;
        // Milliseconds to find the server, connect, send, and wait for each part of the answer.
        check(unsafe { WinHttpSetTimeouts(session.0, 5_000, 10_000, 20_000, 20_000) })?;
        Ok(Self { session })
    }

    /// Sends a request to `https://{host}{path}` and waits for the whole answer. Redirects
    /// are not followed, so that the headers never go to another server.
    pub fn request(
        &self,
        method: &str,
        host: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<Response, Error> {
        let (method, host, path) = (wide(method), wide(host), wide(path));
        let headers = wide(&header_lines(headers)?);
        let size = u32::try_from(body.len()).unwrap_or(u32::MAX);
        let connection = Handle::new(unsafe {
            WinHttpConnect(
                self.session.0,
                host.as_ptr(),
                INTERNET_DEFAULT_HTTPS_PORT,
                0,
            )
        })?;
        let request = Handle::new(unsafe {
            WinHttpOpenRequest(
                connection.0,
                method.as_ptr(),
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        })?;
        let disabled = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES;
        check(unsafe {
            WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_DISABLE_FEATURE,
                (&raw const disabled).cast(),
                size_of_val(&disabled) as u32,
            )
        })?;
        check(unsafe {
            WinHttpSendRequest(
                request.0,
                headers.as_ptr(),
                u32::MAX, // null-terminated
                body.as_ptr().cast(),
                size,
                size,
                0,
            )
        })?;
        check(unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) })?;

        let mut status = 0u32;
        let mut status_size = size_of_val(&status) as u32;
        check(unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&raw mut status).cast(),
                &mut status_size,
                std::ptr::null_mut(),
            )
        })?;
        Ok(Response {
            status: u16::try_from(status).unwrap_or(0),
            // Read to the end, or the connection could not be used again.
            body: read_body(&request)?,
        })
    }
}

/// Longest answer read. DeepL refuses requests over 128 KiB, so its own answers are far
/// shorter: a longer one comes from something else, such as a faulty proxy.
const MAX_BODY: usize = 8 * 1024 * 1024;

fn read_body(request: &Handle) -> Result<Vec<u8>, Error> {
    read_parts(|part| {
        let mut read = 0;
        check(unsafe {
            WinHttpReadData(
                request.0,
                part.as_mut_ptr().cast(),
                part.len() as u32,
                &mut read,
            )
        })?;
        Ok(read as usize)
    })
}

/// Calls `read`, which fills the start of a buffer and returns how much, until it returns 0.
fn read_parts(mut read: impl FnMut(&mut [u8]) -> Result<usize, Error>) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    let mut part = [0u8; 8192];
    loop {
        let len = read(&mut part)?;
        if len == 0 {
            return Ok(body);
        }
        if body.len() + len > MAX_BODY {
            return Err(Error::TooLong);
        }
        body.extend_from_slice(&part[..len]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_end_with_a_line_break() {
        assert_eq!(
            header_lines(&[("A", "1"), ("B", "two words")]),
            Ok("A: 1\r\nB: two words\r\n".to_string())
        );
    }

    #[test]
    fn a_value_cannot_add_another_header() {
        for value in ["a\r\nX: b", "a\nb", "a\0b", "é", "\u{7f}"] {
            assert_eq!(header_lines(&[("A", value)]), Err(Error::InvalidHeader));
        }
    }

    #[test]
    fn an_answer_is_read_to_the_end() {
        let mut parts = ["one ", "two ", "three"].iter();
        let body = read_parts(|buffer| {
            let part = parts.next().map_or("", |p| *p).as_bytes();
            buffer[..part.len()].copy_from_slice(part);
            Ok(part.len())
        });
        assert_eq!(body, Ok(b"one two three".to_vec()));
    }

    #[test]
    fn an_endless_answer_is_given_up() {
        let mut total = 0;
        let body = read_parts(|buffer| {
            total += buffer.len();
            Ok(buffer.len())
        });
        assert_eq!(body, Err(Error::TooLong));
        assert!(total <= MAX_BODY + 8192);
    }

    #[test]
    fn an_error_while_reading_is_passed_on() {
        assert_eq!(
            read_parts(|_| Err(Error::Network(12002))),
            Err(Error::Network(12002))
        );
    }
}
