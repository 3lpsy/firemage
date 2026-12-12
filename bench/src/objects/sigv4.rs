use super::http::{Headers, Reply, send};
use crate::error::{Failure, Outcome};
use crate::jsonio::digest_bytes;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::net::SocketAddr;
use std::time::{SystemTime, UNIX_EPOCH};

const REGION: &str = "garage";
const SIGNED: &str = "host;x-amz-content-sha256;x-amz-date";

fn hmac(key: &[u8], data: &[u8]) -> Outcome<Vec<u8>> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key)
        .map_err(|_| Failure::failed("invalid HMAC key length"))?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

/// The SigV4 signing key for one day, region and service.
pub fn signing_key(secret: &str, date: &str, region: &str, service: &str) -> Outcome<Vec<u8>> {
    [date, region, service, "aws4_request"]
        .iter()
        .try_fold(format!("AWS4{secret}").into_bytes(), |key, part| {
            hmac(&key, part.as_bytes())
        })
}

/// `YYYYMMDDTHHMMSSZ` for a time, from the civil-from-days calendar conversion.
pub fn amz_stamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (days, rest) = (seconds / 86400, seconds % 86400);
    let shifted = days as i64 + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// `urllib.parse.quote(path, safe="/-_.~")`: every other byte outside letters and digits is escaped.
pub fn quote_path(path: &str) -> String {
    path.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Headers for an empty-body request signed over host, content hash and date.
pub fn sign(
    access: &str,
    secret: &str,
    method: &str,
    path: &str,
    query: &str,
    host: &str,
    stamp: &str,
) -> Outcome<Headers> {
    let sha = digest_bytes(b"");
    let canonical = format!(
        "{method}\n{path}\n{query}\nhost:{host}\nx-amz-content-sha256:{sha}\nx-amz-date:{stamp}\n\n{SIGNED}\n{sha}"
    );
    let date = stamp
        .get(..8)
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| Failure::failed("invalid SigV4 date"))?;
    let scope = format!("{date}/{REGION}/s3/aws4_request");
    let material = format!(
        "AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{}",
        digest_bytes(canonical.as_bytes())
    );
    let signature = hex::encode(hmac(
        &signing_key(secret, date, REGION, "s3")?,
        material.as_bytes(),
    )?);
    Ok(vec![
        ("Host".into(), host.into()),
        ("X-Amz-Content-Sha256".into(), sha),
        ("X-Amz-Date".into(), stamp.into()),
        (
            "Authorization".into(),
            format!(
                "AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={SIGNED}, Signature={signature}"
            ),
        ),
    ])
}

/// One signed request against bucket `files`; any error status fails like `urlopen` did.
pub fn signed_request(
    endpoint: &str,
    access: &str,
    secret: &str,
    method: &str,
    key: &str,
    query: &str,
) -> Outcome<Reply> {
    let host = endpoint
        .strip_prefix("http://")
        .ok_or_else(|| Failure::failed("signed requests need a loopback HTTP endpoint"))?;
    let address: SocketAddr = host
        .parse()
        .map_err(|_| Failure::failed("signed requests need a numeric endpoint"))?;
    let path = quote_path(&format!("/files/{key}"));
    let headers = sign(
        access,
        secret,
        method,
        &path,
        query,
        host,
        &amz_stamp(SystemTime::now()),
    )?;
    let target = if query.is_empty() {
        path
    } else {
        format!("{path}?{query}")
    };
    let reply = send(address, method, &target, &headers, b"")?;
    if reply.status >= 400 {
        return Err(Failure::failed(format!("HTTP Error {}", reply.status)));
    }
    Ok(reply)
}
