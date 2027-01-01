use super::*;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(crate) enum Problem {
    #[error("Your S3 storage is unavailable. Check your connection and try again.")]
    Unavailable,
    #[error("Your S3 storage refused these keys. Check the access key and secret.")]
    Access,
    #[error(
        "Ardia can’t read the keys for your S3 storage. Unlock your system keyring, or turn sync off and set up S3 storage again."
    )]
    NoKeys,
    #[error("That S3 bucket doesn’t exist.")]
    NoBucket,
    #[error("Your S3 storage expects a different region.")]
    WrongRegion,
    #[error("Check the S3 endpoint for this bucket’s region.")]
    WrongEndpoint,
    #[error("Check your computer’s clock and try connecting to S3 again.")]
    ClockSkew,
    #[error("Your S3 storage is limiting sync requests.")]
    Limited,
    #[error("Your S3 storage returned an incomplete sync response.")]
    Invalid,
    #[error("This sync file is too large for S3 sync.")]
    TooLarge,
}

impl From<Problem> for S3Refusal {
    fn from(value: Problem) -> Self {
        let fields: &[S3Field] = match value {
            Problem::Access => &[S3Field::AccessKeyId, S3Field::SecretAccessKey],
            Problem::NoBucket => &[S3Field::Bucket],
            Problem::WrongRegion => &[S3Field::Region],
            Problem::WrongEndpoint => &[S3Field::Endpoint],
            Problem::ClockSkew
            | Problem::Unavailable
            | Problem::NoKeys
            | Problem::Limited
            | Problem::Invalid
            | Problem::TooLarge => &[],
        };
        Self::new(value.to_string(), fields)
    }
}

impl From<Problem> for std::io::Error {
    fn from(value: Problem) -> Self {
        Self::other(value)
    }
}

impl From<Problem> for TransportError {
    fn from(value: Problem) -> Self {
        Self::Unreadable(value.to_string())
    }
}

pub(super) fn failure(reply: &Reply) -> Problem {
    let code = error_code(&String::from_utf8_lossy(&reply.body));
    match (reply.status, code.as_deref()) {
        (_, Some("PermanentRedirect")) => Problem::WrongEndpoint,
        (_, Some("RequestTimeTooSkewed")) => Problem::ClockSkew,
        (_, Some("NoSuchBucket")) => Problem::NoBucket,
        (
            _,
            Some(
                "AuthorizationHeaderMalformed"
                | "InvalidRegion"
                | "IllegalLocationConstraintException",
            ),
        ) => Problem::WrongRegion,
        (_, Some("SlowDown"))
        | (StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE, _) => Problem::Limited,
        (StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN, _) => Problem::Access,
        (status, _) if status.is_server_error() => Problem::Unavailable,
        _ => Problem::Invalid,
    }
}
