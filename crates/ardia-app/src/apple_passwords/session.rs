use std::sync::LazyLock;

use aes_gcm::aead::consts::U16;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::aes::Aes128;
use aes_gcm::{AesGcm, Key, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use num_bigint::BigUint;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

type HelperCipher = AesGcm<Aes128, U16>;

const GROUP_BYTES: usize = 384;
const SALT_MAX: usize = 64;
const NONCE_BYTES: usize = 16;
const TAG_BYTES: usize = 16;
const KEY_BYTES: usize = 16;
const RFC_VERIFICATION: u64 = 1;

const PRIME_HEX: &str = concat!(
    "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B30",
    "2B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE6492866",
    "51ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4A",
    "BC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956A",
    "E515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7AB",
    "F5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988",
    "C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF",
);

static PRIME: LazyLock<BigUint> =
    LazyLock::new(|| BigUint::parse_bytes(PRIME_HEX.as_bytes(), 16).expect("the group prime"));
static GENERATOR: LazyLock<BigUint> = LazyLock::new(|| BigUint::from(5u8));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingError {
    WrongCode,
    Refused,
    Unexpected,
}

pub struct Pairing {
    base64: bool,
    tid: String,
    private: Zeroizing<Vec<u8>>,
    public: BigUint,
}

pub struct Verifying {
    session: Session,
    expected: [u8; 32],
}

pub struct Session {
    base64: bool,
    tid: String,
    key: Zeroizing<Vec<u8>>,
}

fn sha(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

fn padded(number: &BigUint) -> Vec<u8> {
    let plain = number.to_bytes_be();
    let mut out = vec![0; GROUP_BYTES.saturating_sub(plain.len())];
    out.extend(plain);
    out
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the system random source");
    bytes
}

fn encode(base64: bool, bytes: &[u8], prefixed: bool) -> String {
    if base64 {
        return STANDARD.encode(bytes);
    }
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    if prefixed {
        format!("0x{digits}")
    } else {
        digits
    }
}

fn decode(base64: bool, text: &str) -> Option<Vec<u8>> {
    if base64 {
        return STANDARD.decode(text).ok();
    }
    let digits = text.strip_prefix("0x").unwrap_or(text);
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let even = if digits.len() % 2 == 1 {
        format!("0{digits}")
    } else {
        digits.to_owned()
    };
    (0..even.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&even[at..at + 2], 16).ok())
        .collect()
}

fn pake(message: &Value) -> String {
    STANDARD.encode(message.to_string())
}

fn unpake(text: &str) -> Option<Value> {
    serde_json::from_slice(&STANDARD.decode(text).ok()?).ok()
}

fn number_in(message: &Value, name: &str) -> Option<u64> {
    let value = message.get(name)?;
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |all, (x, y)| all | (x ^ y)) == 0
}

pub fn object(value: &Value) -> Option<Value> {
    match value {
        Value::Object(_) => Some(value.clone()),
        Value::String(text) => serde_json::from_str(text).ok().filter(Value::is_object),
        _ => None,
    }
}

impl Pairing {
    pub fn new(base64: bool) -> Self {
        let mut id = random::<16>();
        while id[0] == 0 {
            id = random();
        }
        Self::with(base64, id, random())
    }

    fn with(base64: bool, id: [u8; 16], private: [u8; 32]) -> Self {
        let private = Zeroizing::new(private.to_vec());
        let public = GENERATOR.modpow(&BigUint::from_bytes_be(&private), &PRIME);
        Self {
            base64,
            tid: encode(base64, &id, true),
            private,
            public,
        }
    }

    pub fn hello(&self) -> String {
        pake(&json!({
            "TID": self.tid,
            "MSG": 0,
            "A": encode(self.base64, &self.public.to_bytes_be(), true),
            "VER": "1.0",
            "PROTO": [0, 1],
        }))
    }

    pub fn answer(self, reply: &str, code: &str) -> Result<(String, Verifying), PairingError> {
        let message = unpake(reply).ok_or(PairingError::Unexpected)?;
        let bytes = |name: &str, max: usize| {
            message
                .get(name)
                .and_then(Value::as_str)
                .and_then(|text| decode(self.base64, text))
                .filter(|bytes| (1..=max).contains(&bytes.len()))
                .ok_or(PairingError::Unexpected)
        };
        if message.get("TID").and_then(Value::as_str) != Some(self.tid.as_str())
            || number_in(&message, "MSG") != Some(1)
            || message.get("ErrCode").is_some()
        {
            return Err(PairingError::Unexpected);
        }
        let salt = bytes("s", SALT_MAX)?;
        let theirs = BigUint::from_bytes_be(&bytes("B", GROUP_BYTES)?);
        if number_in(&message, "PROTO") != Some(RFC_VERIFICATION) {
            return Err(PairingError::Refused);
        }
        let prime = &*PRIME;
        let reduced = &theirs % prime;
        if reduced == BigUint::ZERO {
            return Err(PairingError::Unexpected);
        }
        let identity = Zeroizing::new(format!("{}:{code}", self.tid));
        let x = BigUint::from_bytes_be(&sha(&[&salt, &sha(&[identity.as_bytes()])]));
        let u = BigUint::from_bytes_be(&sha(&[&padded(&self.public), &padded(&theirs)]));
        let k = BigUint::from_bytes_be(&sha(&[&padded(prime), &padded(&GENERATOR)]));
        let masked = (k * GENERATOR.modpow(&x, prime)) % prime;
        let base = (reduced + prime - masked) % prime;
        let exponent = BigUint::from_bytes_be(&self.private) + u * x;
        let shared = Zeroizing::new(base.modpow(&exponent, prime).to_bytes_be());
        let full = Zeroizing::new(sha(&[&shared]));
        let ours = self.public.to_bytes_be();
        let mixed: Vec<u8> = sha(&[&prime.to_bytes_be()])
            .iter()
            .zip(sha(&[&padded(&GENERATOR)]))
            .map(|(a, b)| a ^ b)
            .collect();
        let proof = sha(&[
            &mixed,
            &sha(&[self.tid.as_bytes()]),
            &salt,
            &ours,
            &theirs.to_bytes_be(),
            &*full,
        ]);
        let sent = pake(&json!({
            "TID": self.tid,
            "MSG": 2,
            "M": encode(self.base64, &proof, false),
        }));
        let expected = sha(&[&ours, &proof, &*full]);
        let session = Session {
            base64: self.base64,
            tid: self.tid,
            key: Zeroizing::new(full[..KEY_BYTES].to_vec()),
        };
        Ok((sent, Verifying { session, expected }))
    }
}

impl Verifying {
    pub fn finish(self, reply: &str) -> Result<Session, PairingError> {
        let message = unpake(reply).ok_or(PairingError::Unexpected)?;
        if message.get("TID").and_then(Value::as_str) != Some(self.session.tid.as_str())
            || number_in(&message, "MSG") != Some(3)
        {
            return Err(PairingError::Unexpected);
        }
        match message.get("ErrCode") {
            None => {}
            Some(_) if number_in(&message, "ErrCode") == Some(0) => {}
            Some(_) if number_in(&message, "ErrCode") == Some(1) => {
                return Err(PairingError::WrongCode);
            }
            Some(_) => return Err(PairingError::Unexpected),
        }
        let proof = message
            .get("HAMK")
            .and_then(Value::as_str)
            .and_then(|text| decode(self.session.base64, text))
            .ok_or(PairingError::Unexpected)?;
        if same(&proof, &self.expected) {
            Ok(self.session)
        } else {
            Err(PairingError::Unexpected)
        }
    }
}

impl Session {
    fn cipher(&self) -> HelperCipher {
        HelperCipher::new(Key::<HelperCipher>::from_slice(&self.key))
    }

    pub fn seal(&self, body: &Value) -> Option<String> {
        let nonce = random::<NONCE_BYTES>();
        let plain = Zeroizing::new(body.to_string());
        let mut sealed = self
            .cipher()
            .encrypt(Nonce::<U16>::from_slice(&nonce), plain.as_bytes())
            .ok()?;
        sealed.extend(nonce);
        Some(json!({ "TID": self.tid, "SDATA": encode(self.base64, &sealed, false) }).to_string())
    }

    pub fn open(&self, sealed: &Value) -> Option<Value> {
        let envelope = object(sealed)?;
        if envelope.get("TID")?.as_str()? != self.tid {
            return None;
        }
        let data = decode(self.base64, envelope.get("SDATA")?.as_str()?)?;
        if data.len() <= NONCE_BYTES + TAG_BYTES {
            return None;
        }
        let (nonce, body) = data.split_at(NONCE_BYTES);
        let plain = Zeroizing::new(
            self.cipher()
                .decrypt(Nonce::<U16>::from_slice(nonce), body)
                .ok()?,
        );
        serde_json::from_slice(&plain).ok().filter(Value::is_object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "123456";

    struct Helper {
        tid: String,
        proof: [u8; 32],
        hamk: [u8; 32],
        key: Vec<u8>,
        reply: String,
    }

    fn helper(hello: &str, code: &str, base64: bool) -> Helper {
        let hello = unpake(hello).unwrap();
        let tid = hello["TID"].as_str().unwrap().to_owned();
        let theirs = BigUint::from_bytes_be(&decode(base64, hello["A"].as_str().unwrap()).unwrap());
        let salt = random::<16>();
        let private = BigUint::from_bytes_be(&random::<32>());
        let prime = &*PRIME;
        let identity = format!("{tid}:{code}");
        let x = BigUint::from_bytes_be(&sha(&[&salt, &sha(&[identity.as_bytes()])]));
        let v = GENERATOR.modpow(&x, prime);
        let k = BigUint::from_bytes_be(&sha(&[&padded(prime), &padded(&GENERATOR)]));
        let public = (k * &v + GENERATOR.modpow(&private, prime)) % prime;
        let u = BigUint::from_bytes_be(&sha(&[&padded(&theirs), &padded(&public)]));
        let shared = ((&theirs * v.modpow(&u, prime)) % prime).modpow(&private, prime);
        let full = sha(&[&shared.to_bytes_be()]);
        let mixed: Vec<u8> = sha(&[&prime.to_bytes_be()])
            .iter()
            .zip(sha(&[&padded(&GENERATOR)]))
            .map(|(a, b)| a ^ b)
            .collect();
        let proof = sha(&[
            &mixed,
            &sha(&[tid.as_bytes()]),
            &salt,
            &theirs.to_bytes_be(),
            &public.to_bytes_be(),
            &full,
        ]);
        let reply = pake(&json!({
            "TID": tid, "MSG": 1, "PROTO": 1,
            "s": encode(base64, &salt, true),
            "B": encode(base64, &public.to_bytes_be(), true),
        }));
        Helper {
            hamk: sha(&[&theirs.to_bytes_be(), &proof, &full]),
            key: full[..KEY_BYTES].to_vec(),
            tid,
            proof,
            reply,
        }
    }

    fn verdict(helper: &Helper, sent: &str, base64: bool) -> String {
        let sent = unpake(sent).unwrap();
        let proof = decode(base64, sent["M"].as_str().unwrap()).unwrap();
        if proof == helper.proof {
            pake(&json!({
                "TID": helper.tid, "MSG": 3, "ErrCode": 0,
                "HAMK": encode(base64, &helper.hamk, true),
            }))
        } else {
            pake(&json!({ "TID": helper.tid, "MSG": 3, "ErrCode": 1 }))
        }
    }

    fn pair(typed: &str, base64: bool) -> (Helper, Result<Session, PairingError>) {
        let pairing = Pairing::new(base64);
        let helper = helper(&pairing.hello(), CODE, base64);
        let (sent, verifying) = pairing.answer(&helper.reply, typed).unwrap();
        let reply = verdict(&helper, &sent, base64);
        (helper, verifying.finish(&reply))
    }

    #[test]
    fn the_right_code_pairs_and_both_sides_share_a_key() {
        for base64 in [true, false] {
            let (helper, session) = pair(CODE, base64);
            assert_eq!(*session.ok().unwrap().key, helper.key);
        }
    }

    #[test]
    fn a_wrong_code_is_named_as_wrong() {
        assert_eq!(pair("654321", true).1.err(), Some(PairingError::WrongCode));
    }

    #[test]
    fn a_helper_that_cannot_prove_the_code_is_refused() {
        let pairing = Pairing::new(true);
        let helper = helper(&pairing.hello(), CODE, true);
        let (_, verifying) = pairing.answer(&helper.reply, "654321").unwrap();
        let forged = pake(&json!({
            "TID": helper.tid, "MSG": 3, "ErrCode": 0, "HAMK": STANDARD.encode(helper.hamk),
        }));
        assert_eq!(
            verifying.finish(&forged).err(),
            Some(PairingError::Unexpected)
        );
    }

    #[test]
    fn a_zero_public_value_never_reaches_the_key() {
        let pairing = Pairing::new(true);
        for theirs in [vec![0], PRIME.to_bytes_be()] {
            let reply = pake(&json!({
                "TID": pairing.tid, "MSG": 1, "PROTO": 1,
                "s": STANDARD.encode([1]), "B": STANDARD.encode(theirs),
            }));
            let copy = Pairing {
                base64: true,
                tid: pairing.tid.clone(),
                private: pairing.private.clone(),
                public: pairing.public.clone(),
            };
            assert_eq!(
                copy.answer(&reply, CODE).err(),
                Some(PairingError::Unexpected)
            );
        }
    }

    #[test]
    fn requests_put_the_nonce_last_and_replies_put_it_first() {
        let (helper, session) = pair(CODE, true);
        let session = session.ok().unwrap();
        let body = json!({ "ACT": 5, "URL": "example.com" });
        let envelope: Value = serde_json::from_str(&session.seal(&body).unwrap()).unwrap();
        let data = STANDARD
            .decode(envelope["SDATA"].as_str().unwrap())
            .unwrap();
        let cipher = HelperCipher::new(Key::<HelperCipher>::from_slice(&helper.key));
        let (sealed, nonce) = data.split_at(data.len() - NONCE_BYTES);
        let plain = cipher
            .decrypt(Nonce::<U16>::from_slice(nonce), sealed)
            .unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&plain).unwrap(), body);

        let nonce = random::<NONCE_BYTES>();
        let mut reply = nonce.to_vec();
        reply.extend(
            cipher
                .encrypt(Nonce::<U16>::from_slice(&nonce), plain.as_slice())
                .unwrap(),
        );
        let sealed = json!({ "TID": helper.tid, "SDATA": STANDARD.encode(&reply) });
        assert_eq!(session.open(&sealed), Some(body.clone()));
        assert_eq!(session.open(&json!(sealed.to_string())), Some(body));
        let last = reply.len() - 1;
        reply[last] ^= 1;
        let changed = json!({ "TID": helper.tid, "SDATA": STANDARD.encode(&reply) });
        assert_eq!(session.open(&changed), None);
        assert_eq!(
            session.open(&json!({ "TID": helper.tid, "SDATA": "AAAA" })),
            None
        );
    }
}
