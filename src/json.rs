//! Tolerant JSON reading. Several courier APIs are only known from
//! third-party code, so field lookups accept the known spellings, ignore case,
//! and search nested objects.

use serde_json::{Map, Value};

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The first value under any of `keys`, at this level or below (breadth first).
pub(crate) fn find<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let mut queue = vec![v];
    while !queue.is_empty() {
        let mut next = Vec::new();
        for node in queue {
            match node {
                Value::Object(m) => {
                    for k in keys {
                        if let Some((_, val)) =
                            m.iter().find(|(mk, val)| eq(mk, k) && !val.is_null())
                        {
                            return Some(val);
                        }
                    }
                    next.extend(m.values());
                }
                Value::Array(a) => next.extend(a.iter()),
                _ => {}
            }
        }
        queue = next;
    }
    None
}

/// A value as a string (numbers and bools converted).
pub(crate) fn as_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Like [`find`], but only matches strings and numbers (skips objects with the same key).
pub(crate) fn find_scalar<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let mut queue = vec![v];
    while !queue.is_empty() {
        let mut next = Vec::new();
        for node in queue {
            match node {
                Value::Object(m) => {
                    for k in keys {
                        if let Some((_, val)) = m
                            .iter()
                            .find(|(mk, val)| eq(mk, k) && (val.is_string() || val.is_number()))
                        {
                            return Some(val);
                        }
                    }
                    next.extend(m.values());
                }
                Value::Array(a) => next.extend(a.iter()),
                _ => {}
            }
        }
        queue = next;
    }
    None
}

pub(crate) fn find_str(v: &Value, keys: &[&str]) -> Option<String> {
    find_scalar(v, keys).and_then(as_string)
}

/// Direct child only.
pub(crate) fn get<'a>(m: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| {
        m.iter()
            .find(|(mk, v)| eq(mk, k) && !v.is_null())
            .map(|(_, v)| v)
    })
}

pub(crate) fn get_str(m: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    get(m, keys).and_then(as_string)
}

/// The first array under any of `keys` (searching nested objects), or the
/// value itself when it is an array.
pub(crate) fn find_array<'a>(v: &'a Value, keys: &[&str]) -> &'a [Value] {
    if let Some(Value::Array(a)) = find(v, keys) {
        return a;
    }
    if let Value::Array(a) = v {
        return a;
    }
    &[]
}

/// Merge `extra` into an object, overriding.
pub(crate) fn merge(mut base: Value, extra: &std::collections::BTreeMap<String, Value>) -> Value {
    if let Value::Object(m) = &mut base {
        for (k, v) in extra {
            m.insert(k.clone(), v.clone());
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_nested_case_insensitive() {
        let v = json!({"dist": {"TrackingNumber": "X1"}, "a": [{"b": 2}]});
        assert_eq!(find_str(&v, &["trackingNumber"]).as_deref(), Some("X1"));
        assert_eq!(find_str(&v, &["b"]).as_deref(), Some("2"));
        assert_eq!(find_str(&v, &["missing"]), None);
        assert!(find_array(&v, &["a"]).len() == 1);
    }
}
