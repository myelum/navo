//! SFTP URI parsing, formatting, traversal guards, and root-jail containment.
//! Validates `sftp://[user@]host[:port][/posix/path]` at the provider boundary.

use navo_core::{Location, ProviderPath};

use super::provider_id;

/// Maximum byte length allowed for an SFTP location string.
pub const MAX_URI_BYTES: usize = 4096;

/// Maximum number of POSIX path segments allowed in an SFTP location.
pub const MAX_PATH_COMPONENTS: usize = 256;

/// Default SSH/SFTP TCP port.
pub const DEFAULT_PORT: u16 = 22;

/// Parsed SFTP endpoint (`[user@]host[:port]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SftpEndpoint {
    /// Optional SSH login username; omitted means fall back to config or OS user.
    pub user: Option<String>,
    /// DNS hostname, IPv4 literal, or unbracketed IPv6 literal.
    pub host: String,
    /// TCP port (defaults to 22).
    pub port: u16,
}

impl SftpEndpoint {
    /// Creates an endpoint from an optional username, host, and port.
    #[must_use]
    pub fn new(user: Option<String>, host: impl Into<String>, port: u16) -> Self {
        Self {
            user,
            host: host.into(),
            port,
        }
    }

    /// Formats the authority segment (`[user@]host[:port]`) with brackets for IPv6 hosts.
    #[must_use]
    pub fn authority(&self) -> String {
        let mut out = String::new();
        if let Some(user) = &self.user {
            out.push_str(user);
            out.push('@');
        }
        if self.host.contains(':') {
            out.push('[');
            out.push_str(&self.host);
            out.push(']');
        } else {
            out.push_str(&self.host);
        }
        if self.port != DEFAULT_PORT {
            out.push(':');
            out.push_str(&self.port.to_string());
        }
        out
    }

    /// Returns the `(host, port)` pair for socket connection and host-key verification.
    #[must_use]
    pub fn socket_addr_pair(&self) -> (&str, u16) {
        (self.host.as_str(), self.port)
    }
}

/// Validated SFTP URI split into endpoint and normalized absolute POSIX path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SftpUri {
    /// Remote server endpoint.
    pub endpoint: SftpEndpoint,
    /// Normalized absolute POSIX path starting with `/` (no trailing `/` unless `"/"`).
    pub path: String,
}

impl SftpUri {
    /// Returns the final path segment, or `"/"` at the remote root.
    #[must_use]
    pub fn file_name(&self) -> &str {
        if self.path == "/" {
            "/"
        } else {
            self.path.rsplit('/').next().unwrap_or("/")
        }
    }

    /// Returns the parent directory path, or `"/"` for top-level entries.
    #[must_use]
    pub fn parent_path(&self) -> &str {
        match self.path.rfind('/') {
            Some(0) | None => "/",
            Some(idx) => &self.path[..idx],
        }
    }
}

/// Errors produced when validating or formatting an SFTP URI.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UriError {
    /// Location does not belong to the `sftp` provider.
    #[error("location is not an sftp URI")]
    WrongProvider,
    /// Location exceeds the maximum byte length.
    #[error("sftp URI exceeds {limit} bytes")]
    TooLong { limit: usize },
    /// Remote path exceeds the maximum segment count.
    #[error("sftp path exceeds {limit} components")]
    TooManyComponents { limit: usize },
    /// Credentials in `user:pass@host` form are forbidden.
    #[error("passwords in sftp URIs are forbidden")]
    PasswordInUri,
    /// URI contains NUL, control characters, `\`, `?`, or `#`.
    #[error("sftp URI contains a forbidden character")]
    InvalidCharacter,
    /// URI has an empty host (such as `sftp:///`).
    #[error("sftp URI host is empty")]
    EmptyHost,
    /// Host syntax (such as unbracketed IPv6 or stray brackets) is invalid.
    #[error("sftp URI host is invalid")]
    InvalidHost,
    /// Port is zero or cannot be parsed as a 16-bit integer.
    #[error("sftp URI port is invalid")]
    InvalidPort,
    /// Path contains `.` or `..` traversal segments.
    #[error("sftp path contains a traversal segment")]
    Traversal,
    /// Userinfo before `@` is empty or contains whitespace.
    #[error("sftp URI username is invalid")]
    InvalidUser,
}

/// Parses and validates an SFTP [`Location`] into an [`SftpUri`].
pub fn parse_location(location: &Location) -> Result<SftpUri, UriError> {
    if location.provider() != &provider_id() {
        return Err(UriError::WrongProvider);
    }
    if location.as_str().len() > MAX_URI_BYTES {
        return Err(UriError::TooLong {
            limit: MAX_URI_BYTES,
        });
    }
    let text = location.path().to_text();
    check_forbidden_chars(&text)?;
    let (authority, raw_path) = match text.find('/') {
        Some(idx) => (&text[..idx], &text[idx..]),
        None => (text.as_str(), "/"),
    };
    let endpoint = parse_authority(authority)?;
    let path = normalize_posix_path(raw_path)?;
    Ok(SftpUri { endpoint, path })
}

/// Builds a validated SFTP [`Location`] from an endpoint and remote POSIX path.
pub fn build_location(endpoint: &SftpEndpoint, remote_path: &str) -> Result<Location, UriError> {
    if endpoint.port == 0 {
        return Err(UriError::InvalidPort);
    }
    validate_host(&endpoint.host)?;
    if let Some(user) = &endpoint.user {
        validate_user(user)?;
    }
    check_forbidden_chars(remote_path)?;
    let normalized = normalize_posix_path(remote_path)?;
    let body = format!("{}{}", endpoint.authority(), normalized);
    let location = Location::with_provider(provider_id(), ProviderPath::from_text(&body))
        .map_err(|_| UriError::InvalidCharacter)?;
    if location.as_str().len() > MAX_URI_BYTES {
        return Err(UriError::TooLong {
            limit: MAX_URI_BYTES,
        });
    }
    Ok(location)
}

/// Validates and normalizes an optional `root_jail` POSIX directory path.
pub fn normalize_jail(jail: &str) -> Result<String, UriError> {
    if !jail.starts_with('/') {
        return Err(UriError::InvalidCharacter);
    }
    check_forbidden_chars(jail)?;
    normalize_posix_path(jail)
}

/// Returns `true` when `canonical_path` is equal to or nested beneath `normalized_jail`.
#[must_use]
pub fn within_jail(canonical_path: &str, normalized_jail: &str) -> bool {
    if !canonical_path.starts_with('/') {
        return false;
    }
    if normalized_jail == "/" {
        return true;
    }
    canonical_path == normalized_jail
        || canonical_path
            .strip_prefix(normalized_jail)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Returns `true` when a server-returned directory entry filename is safe to expose.
#[must_use]
pub fn is_safe_entry_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\0')
}

fn check_forbidden_chars(text: &str) -> Result<(), UriError> {
    if text
        .bytes()
        .any(|b| b == 0 || b < 0x20 || b == 0x7f || matches!(b, b'\\' | b'?' | b'#'))
    {
        return Err(UriError::InvalidCharacter);
    }
    Ok(())
}

fn parse_authority(authority: &str) -> Result<SftpEndpoint, UriError> {
    if authority.is_empty() {
        return Err(UriError::EmptyHost);
    }
    let (user, host_port) = match authority.split_once('@') {
        Some((userinfo, rest)) => {
            if rest.contains('@') {
                return Err(UriError::InvalidHost);
            }
            validate_user(userinfo)?;
            (Some(userinfo.to_owned()), rest)
        }
        None => (None, authority),
    };
    let (host, port) = parse_host_port(host_port)?;
    Ok(SftpEndpoint { user, host, port })
}

fn validate_user(user: &str) -> Result<(), UriError> {
    if user.contains(':') {
        return Err(UriError::PasswordInUri);
    }
    if user.is_empty() || user.bytes().any(|b| b.is_ascii_whitespace() || b == b'@') {
        return Err(UriError::InvalidUser);
    }
    Ok(())
}

fn parse_host_port(host_port: &str) -> Result<(String, u16), UriError> {
    if host_port.is_empty() {
        return Err(UriError::EmptyHost);
    }
    if let Some(rest) = host_port.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or(UriError::InvalidHost)?;
        validate_ipv6_host(host)?;
        let port = match tail {
            "" => DEFAULT_PORT,
            tail => parse_port(tail.strip_prefix(':').ok_or(UriError::InvalidHost)?)?,
        };
        return Ok((host.to_owned(), port));
    }
    if host_port.contains('[') || host_port.contains(']') {
        return Err(UriError::InvalidHost);
    }
    let (host, port) = match host_port.split_once(':') {
        Some((h, p)) => (h, parse_port(p)?),
        None => (host_port, DEFAULT_PORT),
    };
    validate_plain_host(host)?;
    Ok((host.to_owned(), port))
}

fn parse_port(raw: &str) -> Result<u16, UriError> {
    let port: u16 = raw.parse().map_err(|_| UriError::InvalidPort)?;
    if port == 0 {
        return Err(UriError::InvalidPort);
    }
    Ok(port)
}

fn validate_host(host: &str) -> Result<(), UriError> {
    if host.contains(':') {
        validate_ipv6_host(host)
    } else {
        validate_plain_host(host)
    }
}

fn validate_plain_host(host: &str) -> Result<(), UriError> {
    if host.is_empty() {
        return Err(UriError::EmptyHost);
    }
    if host
        .bytes()
        .any(|b| b.is_ascii_whitespace() || matches!(b, b'@' | b':' | b'[' | b']' | b'/'))
    {
        return Err(UriError::InvalidHost);
    }
    Ok(())
}

fn validate_ipv6_host(host: &str) -> Result<(), UriError> {
    if host.is_empty() || !host.contains(':') {
        return Err(UriError::InvalidHost);
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.'))
    {
        return Err(UriError::InvalidHost);
    }
    Ok(())
}

fn normalize_posix_path(raw: &str) -> Result<String, UriError> {
    let mut segments = Vec::new();
    for segment in raw.split('/') {
        if segment.is_empty() {
            continue;
        }
        if segment == "." || segment == ".." {
            return Err(UriError::Traversal);
        }
        segments.push(segment);
        if segments.len() > MAX_PATH_COMPONENTS {
            return Err(UriError::TooManyComponents {
                limit: MAX_PATH_COMPONENTS,
            });
        }
    }
    if segments.is_empty() {
        Ok("/".to_owned())
    } else {
        Ok(format!("/{}", segments.join("/")))
    }
}
