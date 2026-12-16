//! Identity and hashing for Commons findings. These definitions are the
//! contract: change them and every stored hash stops matching, so they are
//! versioned (`hal.commons.v1`) and pinned by test vectors below.

use serde_json::Value;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

/// Domain separator for context hashes; bump the version to change the rules.
pub const CONTEXT_DOMAIN: &str = "hal.commons.v1";

/// Canonical JSON: object keys sorted (by UTF-8 bytes) at every level, no
/// insignificant whitespace, strings and numbers as serde_json writes them.
/// Two context keys that mean the same thing hash the same.
pub fn canonical_json(v: &Value) -> String {
    let mut out = String::new();
    write_canonical(v, &mut out);
    out
}

fn write_canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).expect("string"));
                out.push(':');
                write_canonical(&m[*k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).expect("scalar")),
    }
}

/// The question as it's matched: Unicode NFC (so a Devanagari word typed
/// with composed or decomposed marks is the same), lowercase, whitespace
/// collapsed to single spaces, trimmed.
pub fn normalize_question(q: &str) -> String {
    let nfc: String = q.nfc().collect();
    nfc.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// sha256("hal.commons.v1" 0x00 normalized-question 0x00 canonical-context).
pub fn context_hash(question: &str, context_key: &Value) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(CONTEXT_DOMAIN.as_bytes());
    h.update([0u8]);
    h.update(normalize_question(question).as_bytes());
    h.update([0u8]);
    h.update(canonical_json(context_key).as_bytes());
    h.finalize().into()
}

/// sha256 of the body exactly as stored: no trimming, no normalization.
pub fn content_sha256(body: &str) -> [u8; 32] {
    Sha256::digest(body.as_bytes()).into()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_json_sorts_keys_at_every_level() {
        let a =
            json!({"repo": "lab/tok", "dataset": {"ver": 3, "name": "ne-wiki"}, "model": "bge-m3"});
        let b =
            json!({"model": "bge-m3", "dataset": {"name": "ne-wiki", "ver": 3}, "repo": "lab/tok"});
        assert_eq!(canonical_json(&a), canonical_json(&b));
        assert_eq!(
            canonical_json(&a),
            r#"{"dataset":{"name":"ne-wiki","ver":3},"model":"bge-m3","repo":"lab/tok"}"#
        );
        // Arrays keep their order: order can be meaningful.
        assert_ne!(
            canonical_json(&json!([1, 2])),
            canonical_json(&json!([2, 1]))
        );
    }

    #[test]
    fn questions_match_across_case_spacing_and_unicode_forms() {
        // "नेपाली" with a precomposed vs decomposed nukta-free sequence is the
        // same text; NFC makes composed/decomposed forms of é identical too.
        let composed = "Café  tokenizer\tFERTILITY ";
        let decomposed = "cafe\u{301} tokenizer fertility";
        assert_eq!(normalize_question(composed), normalize_question(decomposed));
        assert_eq!(
            context_hash(composed, &json!({})),
            context_hash(decomposed, &json!({}))
        );
        assert_eq!(normalize_question("  नेपाली   टोकनाइजर "), "नेपाली टोकनाइजर");
    }

    #[test]
    fn context_changes_the_hash_and_bodies_hash_byte_exact() {
        let q = "fertility of the Nepali tokenizer";
        assert_ne!(
            context_hash(q, &json!({"commit": "a1"})),
            context_hash(q, &json!({"commit": "a2"}))
        );
        // Bodies are not normalized: a trailing newline is a different body.
        assert_ne!(content_sha256("1.42\n"), content_sha256("1.42"));
        assert_ne!(content_sha256("a\r\nb"), content_sha256("a\nb"));
    }

    /// Pinned vectors (computed independently with Python's hashlib): if
    /// these change, stored hashes no longer match.
    #[test]
    fn hash_rules_are_pinned() {
        assert_eq!(
            hex(&content_sha256("नमस्ते")),
            "ddb08d77c2d511947652161b35987022711aa216387b041dd459a03eb66a8304"
        );
        assert_eq!(
            hex(&content_sha256("abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&context_hash(
                "What   is X?",
                &json!({"b": 1, "a": [true, null]})
            )),
            "d70a278c8353d45764d90b65ba83f2f3308faefc8e0b36554a5525aabe3d0f92"
        );
    }
}
