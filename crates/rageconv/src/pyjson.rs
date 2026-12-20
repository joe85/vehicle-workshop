//! `json.dumps(value, indent=N)` compatible writer (Python defaults: ensure_ascii, allow_nan, float repr),
//! so Rust report files can be diffed against the Python ones.
use crate::npcompat::py_float_repr;
use crate::value::Value;

pub fn dumps(v: &Value, indent: Option<usize>) -> String {
    let mut s = String::new();
    write(v, indent, 0, &mut s);
    s
}

fn esc(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7E => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn float(f: f64) -> String {
    if f.is_nan() {
        "NaN".into()
    } else if f.is_infinite() {
        if f > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else {
        py_float_repr(f)
    }
}

fn key(k: &Value) -> String {
    match k {
        Value::Str(s) => s.clone(),
        Value::Int(i) => i.to_string(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::None => "null".into(),
        Value::Float(f) => float(*f),
        Value::Np(a) => {
            if matches!(a.dtype, crate::value::DType::F32 | crate::value::DType::F64) {
                float(a.get_f64(0))
            } else {
                a.get_int(0).to_string()
            }
        }
        other => crate::value::short(other),
    }
}

fn nl(indent: Option<usize>, level: usize, out: &mut String) {
    if let Some(n) = indent {
        out.push('\n');
        out.push_str(&" ".repeat(n * level));
    }
}

fn write(v: &Value, indent: Option<usize>, level: usize, out: &mut String) {
    let item_sep = if indent.is_some() { "," } else { ", " };
    match v {
        Value::None => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) => out.push_str(&float(*f)),
        Value::Str(s) => esc(s, out),
        Value::List(items) | Value::Tuple(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(item_sep);
                }
                nl(indent, level + 1, out);
                write(x, indent, level + 1, out);
            }
            nl(indent, level, out);
            out.push(']');
        }
        Value::Dict(d) => {
            if d.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, x)) in d.iter().enumerate() {
                if i > 0 {
                    out.push_str(item_sep);
                }
                nl(indent, level + 1, out);
                esc(&key(k), out);
                out.push_str(": ");
                write(x, indent, level + 1, out);
            }
            nl(indent, level, out);
            out.push('}');
        }
        Value::Np(a) => {
            // json.dump(default=str) on numpy scalars: str(x)
            let s = if matches!(a.dtype, crate::value::DType::F32 | crate::value::DType::F64) {
                float(a.get_f64(0))
            } else {
                a.get_int(0).to_string()
            };
            esc(&s, out)
        }
        other => esc(&crate::value::short(other), out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Dict;
    #[test]
    fn matches_python_layout() {
        let mut d = Dict::new();
        d.set("a", Value::List(vec![Value::Int(1), Value::Float(2.5)]));
        d.set("b", "é");
        d.set("c", Value::List(vec![]));
        // python: json.dumps({"a":[1,2.5],"b":"é","c":[]}, indent=1)
        assert_eq!(
            dumps(&Value::Dict(d), Some(1)),
            "{\n \"a\": [\n  1,\n  2.5\n ],\n \"b\": \"\\u00e9\",\n \"c\": []\n}"
        );
    }
}
