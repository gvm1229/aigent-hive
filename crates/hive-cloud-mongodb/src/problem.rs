//! Why a call failed, as one word. Server and driver texts are read here and go no further.

use mongodb::error::{Error, ErrorKind, WriteFailure};
use serde::Serialize;
use std::io;

/// Hive turns each word into its own error. Hive's list is in `knowledge/cloud/mongodb.rs`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Problem {
    Unauthorized,
    RateLimited,
    /// The cluster has no address: it is asleep or gone.
    Paused,
    Restricted,
    Database,
    TimedOut,
    Offline,
    /// The cluster has an address, but it turns this computer away. Atlas does this when the
    /// internet address of the computer is not on its list.
    AddressNotAllowed,
    Untrusted,
    TooLarge,
    NotInstalled,
    UpdateRequired,
    InvalidTarget,
    InvalidRequest,
    InvalidResponse,
}

/// `last_check` is the driver's last failed attempt to reach a server. The driver itself only
/// says that no server could be chosen.
pub(crate) fn problem(error: &Error, last_check: Option<&Error>) -> Problem {
    match error.kind.as_ref() {
        ErrorKind::Authentication { .. } => Problem::Unauthorized,
        ErrorKind::Command(command) => code_problem(command.code, &command.message),
        ErrorKind::Write(WriteFailure::WriteError(write)) => {
            code_problem(write.code, &write.message)
        }
        ErrorKind::Write(WriteFailure::WriteConcernError(concern)) => {
            code_problem(concern.code, &concern.message)
        }
        ErrorKind::InsertMany(insert) => insert
            .write_errors
            .iter()
            .flatten()
            .map(|write| code_problem(write.code, &write.message))
            .next()
            .unwrap_or(Problem::Database),
        ErrorKind::DnsResolve { message, .. } => name_problem(message),
        ErrorKind::Io(error) => match reach_problem(error) {
            // An open connection broke. The address was allowed a moment ago.
            Problem::AddressNotAllowed => Problem::Offline,
            other => other,
        },
        ErrorKind::ServerSelection { .. } | ErrorKind::ConnectionPoolCleared { .. } => {
            match last_check.map(|error| error.kind.as_ref()) {
                Some(ErrorKind::Io(error)) => reach_problem(error),
                Some(_) => problem(last_check.expect("matched above"), None),
                None => Problem::TimedOut,
            }
        }
        ErrorKind::BsonDeserialization(_) | ErrorKind::InvalidResponse { .. } => {
            Problem::InvalidResponse
        }
        ErrorKind::BsonSerialization(_) => Problem::TooLarge,
        _ => Problem::Database,
    }
}

/// The name service answered that the cluster has no entry, or did not answer at all. The
/// driver tells these apart only in its text, checked with version 3.11.0.
fn name_problem(message: &str) -> Problem {
    if message.contains("no records") {
        Problem::Paused
    } else {
        Problem::Offline
    }
}

/// Why no first connection was made, after the name was found.
fn reach_problem(error: &io::Error) -> Problem {
    if let Some(tls) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
    {
        // Atlas ends the handshake with an alert when the address is not on the list. A
        // certificate problem is found on this side and has its own kind.
        return match tls {
            rustls::Error::AlertReceived(_) => Problem::AddressNotAllowed,
            _ => Problem::Untrusted,
        };
    }
    match error.kind() {
        io::ErrorKind::TimedOut
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::UnexpectedEof => Problem::AddressNotAllowed,
        _ => Problem::Offline,
    }
}

fn code_problem(code: i32, message: &str) -> Problem {
    match code {
        // 8000 is Atlas' own code for several reasons; only its text tells them apart.
        8000 if message.contains("quota") => Problem::Restricted,
        8000 if message.contains("auth") || message.contains("not allowed") => {
            Problem::Unauthorized
        }
        13 | 18 => Problem::Unauthorized,
        // Out of disk space.
        14031 => Problem::Restricted,
        26 => Problem::NotInstalled,
        50 | 262 => Problem::TimedOut,
        // Another computer kept writing until the time for retries was over, or the
        // cluster refuses more requests for now.
        112 | 246 | 251 | 462 | 16500 => Problem::RateLimited,
        10334 | 17280 | 17419 | 17420 => Problem::TooLarge,
        // The server is stopping or another one takes over.
        91 | 189 | 10107 | 11600 | 11602 | 13435 | 13436 => Problem::Offline,
        _ => Problem::Database,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_codes_and_network_failures_have_their_own_words() {
        for (code, message, expected) in [
            (
                8000,
                "bad auth : Authentication failed.",
                Problem::Unauthorized,
            ),
            (
                8000,
                "user is not allowed to do action [insert]",
                Problem::Unauthorized,
            ),
            (
                8000,
                "you are over your space quota, using 512 MB of 512 MB",
                Problem::Restricted,
            ),
            (8000, "something new", Problem::Database),
            (13, "", Problem::Unauthorized),
            (18, "", Problem::Unauthorized),
            (26, "", Problem::NotInstalled),
            (50, "", Problem::TimedOut),
            (112, "", Problem::RateLimited),
            (10334, "", Problem::TooLarge),
            (11600, "", Problem::Offline),
            (9, "", Problem::Database),
        ] {
            assert_eq!(code_problem(code, message), expected, "{code} {message}");
        }
        let missing = "DNS error: no records found for Query { query_type: SRV }";
        assert_eq!(name_problem(missing), Problem::Paused);
        assert_eq!(
            name_problem("DNS error: request timed out"),
            Problem::Offline
        );
        let alert = rustls::Error::AlertReceived(rustls::AlertDescription::InternalError);
        let certificate =
            rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer);
        for (error, expected) in [
            (
                io::Error::new(io::ErrorKind::InvalidData, alert),
                Problem::AddressNotAllowed,
            ),
            (
                io::Error::new(io::ErrorKind::InvalidData, certificate),
                Problem::Untrusted,
            ),
            (io::ErrorKind::TimedOut.into(), Problem::AddressNotAllowed),
            (
                io::ErrorKind::ConnectionReset.into(),
                Problem::AddressNotAllowed,
            ),
            (io::ErrorKind::NetworkUnreachable.into(), Problem::Offline),
            (io::ErrorKind::HostUnreachable.into(), Problem::Offline),
            (io::ErrorKind::ConnectionRefused.into(), Problem::Offline),
        ] {
            assert_eq!(reach_problem(&error), expected, "{error:?}");
        }
        // The same broken pipe later in the work only means that the internet is gone.
        let broken: Error = io::Error::from(io::ErrorKind::ConnectionReset).into();
        assert_eq!(problem(&broken, None), Problem::Offline);
    }
}
