// SPDX-License-Identifier: Apache-2.0

//! The JSON reader and writer against a table of valid and invalid
//! documents, truncation, mutation, and a deterministic random round trip.

use std::io::Cursor;

use super::*;

fn ok(text: &str) -> Value {
    match parse(text) {
        Ok(v) => v,
        Err(e) => panic!("{text:?} should parse: {e}"),
    }
}

fn err(text: &str) -> JsonError {
    match parse(text) {
        Ok(v) => panic!("{text:?} should not parse, got {v:?}"),
        Err(e) => e,
    }
}

fn string(text: &str) -> String {
    match ok(text) {
        Value::String(s) => s,
        other => panic!("{text:?} is not a string: {other:?}"),
    }
}

/// A deterministic xorshift generator (no dependencies).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn valid_documents_write_back_compactly() {
    let cases: &[(&str, &str)] = &[
        ("null", "null"),
        ("true", "true"),
        ("false", "false"),
        ("0", "0"),
        ("  \t\r\n 42 \n", "42"),
        ("[]", "[]"),
        ("{}", "{}"),
        (" [ ] ", "[]"),
        (" { } ", "{}"),
        ("[1,2,3]", "[1,2,3]"),
        ("[ 1 , 2 ,\n3 ]", "[1,2,3]"),
        (
            r#"{"a":1,"b":[true,null],"c":{"d":"e"}}"#,
            r#"{"a":1,"b":[true,null],"c":{"d":"e"}}"#,
        ),
        (r#"{ "a" : 1 , "b" : [ ] }"#, r#"{"a":1,"b":[]}"#),
        (r#"[[[[]]]]"#, "[[[[]]]]"),
        (r#"[{},[],{"":[]}]"#, r#"[{},[],{"":[]}]"#),
        (r#""""#, r#""""#),
        (r#"{"":1}"#, r#"{"":1}"#),
        (
            "[1.5,-2.25,1e3,1E3,1e+3,1e-3,0.5e1]",
            "[1.5,-2.25,1000.0,1000.0,1000.0,0.001,5.0]",
        ),
        ("[-0.0,0.0,0e0,-0e5]", "[-0.0,0.0,0.0,-0.0]"),
        ("-0", "-0"),
        ("[-0,0]", "[-0,0]"),
    ];
    for (text, expected) in cases {
        assert_eq!(ok(text).to_json(), *expected, "document {text:?}");
    }
}

#[test]
fn every_escape() {
    assert_eq!(string(r#""\"""#), "\"");
    assert_eq!(string(r#""\\""#), "\\");
    assert_eq!(string(r#""\/""#), "/");
    assert_eq!(string(r#""\b""#), "\u{8}");
    assert_eq!(string(r#""\f""#), "\u{c}");
    assert_eq!(string(r#""\n""#), "\n");
    assert_eq!(string(r#""\r""#), "\r");
    assert_eq!(string(r#""\t""#), "\t");
    assert_eq!(string(r#""\u0041""#), "A");
    assert_eq!(string(r#""\u00e9""#), "é");
    assert_eq!(string(r#""\u00E9""#), "é");
    assert_eq!(string(r#""\u0000""#), "\0");
    assert_eq!(string(r#""\u001f""#), "\u{1f}");
    assert_eq!(string(r#""\u20ac""#), "€");
    assert_eq!(string(r#""a\nb\tc\\d\"e""#), "a\nb\tc\\d\"e");
    assert_eq!(string(r#""x\u0041y\u0042z""#), "xAyBz");
    // Text between escapes survives, including multi-byte characters.
    assert_eq!(string("\"é\\n😀\\t€\""), "é\n😀\t€");
    // A raw non-ASCII character is accepted.
    assert_eq!(string("\"😀\""), "😀");
    assert_eq!(string("\"\u{7f}\""), "\u{7f}");
}

#[test]
fn surrogate_escapes_follow_go() {
    // A pair is one character.
    assert_eq!(string(r#""\ud83d\ude00""#), "😀");
    assert_eq!(string(r#""\uD83D\uDE00""#), "😀");
    assert_eq!(string(r#""\ud800\udc00""#), "\u{10000}");
    assert_eq!(string(r#""\udbff\udfff""#), "\u{10ffff}");
    // Unpaired surrogates become U+FFFD, and what follows is read normally.
    assert_eq!(string(r#""\ud83d""#), "\u{fffd}");
    assert_eq!(string(r#""\ud83dx""#), "\u{fffd}x");
    assert_eq!(string(r#""\ude00""#), "\u{fffd}");
    assert_eq!(string(r#""\ude00\ud83d""#), "\u{fffd}\u{fffd}");
    assert_eq!(string(r#""\ud83d\ud83d""#), "\u{fffd}\u{fffd}");
    assert_eq!(string(r#""\ud83d\ud83d\ude00""#), "\u{fffd}😀");
    assert_eq!(string(r#""\ud83d\u0041""#), "\u{fffd}A");
    assert_eq!(string(r#""\ud83d\n""#), "\u{fffd}\n");
    assert_eq!(string(r#""\ude00\ude00""#), "\u{fffd}\u{fffd}");
    // A bad second escape is still an error in its own right.
    err(r#""\ud83d\u12""#);
    err(r#""\ud83d\uzzzz""#);
}

#[test]
fn invalid_documents() {
    let cases: &[&str] = &[
        "",
        "   ",
        "nul",
        "nulll",
        "True",
        "tru",
        "falsey",
        "[",
        "]",
        "{",
        "}",
        "[1,]",
        "[,1]",
        "[1 2]",
        "[1;2]",
        r#"{"a"}"#,
        r#"{"a":}"#,
        r#"{"a":1,}"#,
        r#"{,"a":1}"#,
        r#"{"a" 1}"#,
        r#"{a:1}"#,
        "{'a':1}",
        r#"{1:1}"#,
        r#"{"a":1 "b":2}"#,
        "[1] [2]",
        "1 2",
        "{} x",
        "\"abc",
        "\"abc\\",
        "\"\\u12\"",
        "\"\\u12G4\"",
        "\"\\x41\"",
        "\"\\a\"",
        "\"\\'\"",
        "\"\\ \"",
        "\"a\nb\"",
        "\"a\tb\"",
        "\"\u{0}\"",
        "\"\u{1f}\"",
        "'a'",
        "+1",
        "-",
        "--1",
        "-a",
        "01",
        "-01",
        "00",
        "1.",
        ".5",
        "-.5",
        "1.e3",
        "1e",
        "1e+",
        "1e-",
        "1.5.5",
        "1e5e5",
        "0x10",
        "1_000",
        "NaN",
        "Infinity",
        "-Infinity",
        "[01]",
        "\u{feff}1",
        "\u{c}1",
        "[1,2",
        r#"{"a":1"#,
        "/* c */ 1",
        "// c\n1",
    ];
    for text in cases {
        let e = err(text);
        assert!(!e.message.is_empty(), "{text:?}");
        assert!(e.offset <= text.len(), "{text:?}: offset {}", e.offset);
        assert!(e.line >= 1 && e.column >= 1, "{text:?}");
    }
}

#[test]
fn error_positions() {
    let e = err("[1,\n  2,\n  x]");
    assert_eq!((e.offset, e.line, e.column), (11, 3, 3), "{e}");
    assert_eq!(
        e.to_string(),
        "json: unexpected character 'x' at line 3, column 3 (byte offset 11)"
    );
    let e = err("[1,2");
    assert_eq!((e.offset, e.line, e.column), (4, 1, 5));
    let e = err("01");
    assert_eq!(e.offset, 1);
    let e = err("\"ab\ncd\"");
    assert_eq!((e.offset, e.line), (3, 1));
    assert!(e.message.contains("control"), "{e}");
    let e = err("\"abc");
    assert_eq!(e.offset, 0);
    assert!(e.message.contains("unterminated"), "{e}");
    let e = err("1 2");
    assert_eq!(e.offset, 2);
    // A byte that is not UTF-8 inside a string is reported where it is.
    let e = parse_bytes(b"[\"a\xffb\"]").unwrap_err();
    assert_eq!(e.offset, 3);
    assert!(e.message.contains("UTF-8"), "{e}");
    // A truncated multi-byte character as well.
    let e = parse_bytes(b"\"\xf0\x9f\"").unwrap_err();
    assert!(e.message.contains("UTF-8"), "{e}");
}

#[test]
fn numbers() {
    let int = |text: &str| ok(text).as_i64();
    assert_eq!(int("0"), Some(0));
    assert_eq!(int("-1"), Some(-1));
    assert_eq!(int("9007199254740993"), Some(9_007_199_254_740_993));
    assert_eq!(int("9223372036854775807"), Some(i64::MAX));
    assert_eq!(int("-9223372036854775808"), Some(i64::MIN));
    assert_eq!(int("-9223372036854775807"), Some(i64::MIN + 1));
    assert_eq!(int("-0"), Some(0));
    assert_eq!(ok("-0"), Value::Number(Number::NegativeZero));
    assert_eq!(ok("0"), Value::Number(Number::Int(0)));
    // Beyond i64: a float, not an integer.
    for text in [
        "9223372036854775808",
        "-9223372036854775809",
        "18446744073709551616",
        "99999999999999999999999999999",
        "-99999999999999999999999999999",
    ] {
        assert_eq!(int(text), None, "{text}");
        let n = ok(text);
        assert!(matches!(n, Value::Number(Number::Float(_))), "{text}");
    }
    assert_eq!(
        ok("9223372036854775808").as_number().map(Number::as_f64),
        Some(9_223_372_036_854_775_808.0)
    );
    // A fraction or exponent makes a float, even a whole one.
    for text in ["1.0", "1e0", "1E2", "-5e-1", "0.0"] {
        assert_eq!(int(text), None, "{text}");
    }
    let f64_of = |text: &str| ok(text).as_number().map(Number::as_f64).unwrap();
    let f32_of = |text: &str| ok(text).as_number().map(Number::as_f32).unwrap();
    assert_eq!(f64_of("1.5"), 1.5);
    assert_eq!(f64_of("1e3"), 1000.0);
    assert_eq!(f64_of("1.7976931348623157e308"), f64::MAX);
    assert_eq!(f64_of("5e-324"), 5e-324);
    assert_eq!(f64_of("4.9e-324"), 5e-324);
    assert_eq!(f64_of("1e-400"), 0.0);
    assert_eq!(f64_of("1e400"), f64::INFINITY);
    assert_eq!(f64_of("-1e400"), f64::NEG_INFINITY);
    assert_eq!(f64_of("0.1"), 0.1);
    assert!(f64_of("-0.0").is_sign_negative());
    assert!(f64_of("-0").is_sign_negative());
    assert!(!f64_of("0").is_sign_negative());
    assert!(f32_of("-0").is_sign_negative());
    // An integer token read as a float is correctly rounded.
    assert_eq!(f64_of("9007199254740993"), 9_007_199_254_740_992.0);
    assert_eq!(f32_of("16777217"), 16_777_216.0);
    assert_eq!(f32_of("3.4028235e+38"), f32::MAX);
    assert_eq!(f32_of("1e-45"), f32::from_bits(1));
    assert_eq!(f32_of("1e39"), f32::INFINITY);
    assert_eq!(f32_of("1e-50"), 0.0);
    // The f32 is rounded from the token, not from the f64: this decimal is
    // just above the midpoint of two f32s but its f64 lands on the midpoint.
    let midpoint = "1.0000000596046447753906250001";
    assert_eq!(f64_of(midpoint), 1.000_000_059_604_644_775_390_625);
    assert_eq!(f32_of(midpoint), 1.000_000_1);
    let via_double = f64_of(midpoint) as f32;
    assert_eq!(
        via_double, 1.0,
        "double rounding differs, which is the point"
    );
}

#[test]
fn float_text_is_kept_on_request() {
    let options = Options {
        float_text: true,
        ..Options::default()
    };
    let doc = parse_with(
        b"[1.0, 3.4028235e+38, 1e2, 7, -0, 12345678901234567890]",
        options,
    )
    .unwrap();
    assert_eq!(
        doc.to_json(),
        "[1.0,3.4028235e+38,1e2,7,-0,12345678901234567890]"
    );
    let doc = ok("[1.0,3.4028235e+38,1e2,7,-0,12345678901234567890]");
    assert_eq!(
        doc.to_json(),
        "[1.0,3.4028235e38,100.0,7,-0,1.2345678901234567e19]"
    );
}

#[test]
fn objects_keep_order_and_last_duplicate_wins() {
    let v = ok(r#"{"b":1,"a":2,"c":3}"#);
    let keys: Vec<&str> = v.as_object().unwrap().iter().map(|(k, _)| k).collect();
    assert_eq!(keys, ["b", "a", "c"]);
    assert_eq!(v.get("a").and_then(Value::as_i64), Some(2));
    assert_eq!(v.get("missing"), None);
    assert_eq!(Value::Null.get("a"), None);

    let v = ok(r#"{"a":1,"b":2,"a":3}"#);
    assert_eq!(v.to_json(), r#"{"a":3,"b":2}"#);
    assert_eq!(v.as_object().unwrap().len(), 2);

    // Past the point where keys are indexed while parsing.
    let mut text = String::from("{");
    for i in 0..100 {
        write!(text, "\"k{i}\":{i},").unwrap();
    }
    text.push_str("\"k3\":\"x\",\"k99\":\"y\",\"k0\":\"z\"}");
    let v = ok(&text);
    let o = v.as_object().unwrap();
    assert_eq!(o.len(), 100);
    assert_eq!(o.get("k3").and_then(Value::as_str), Some("x"));
    assert_eq!(o.get("k99").and_then(Value::as_str), Some("y"));
    assert_eq!(o.get("k0").and_then(Value::as_str), Some("z"));
    assert_eq!(o.get("k50").and_then(Value::as_i64), Some(50));
    assert_eq!(o.iter().next().map(|(k, _)| k), Some("k0"));
    assert_eq!(o.iter().last().map(|(k, _)| k), Some("k99"));

    let mut o = Object::new();
    o.insert("x".into(), Value::Null);
    o.insert("y".into(), Value::Bool(true));
    o.insert("x".into(), Value::Bool(false));
    assert_eq!(Value::Object(o).to_json(), r#"{"x":false,"y":true}"#);
}

#[test]
fn accessors() {
    let v = ok(r#"{"s":"x","n":1,"b":true,"a":[1],"o":{},"z":null}"#);
    assert_eq!(v.get("s").and_then(Value::as_str), Some("x"));
    assert_eq!(v.get("n").and_then(Value::as_i64), Some(1));
    assert_eq!(v.get("b").and_then(Value::as_bool), Some(true));
    assert_eq!(
        v.get("a").and_then(Value::as_array).map(<[Value]>::len),
        Some(1)
    );
    assert!(v.get("o").and_then(Value::as_object).unwrap().is_empty());
    assert!(v.get("z").unwrap().is_null());
    assert!(v.as_object().unwrap().contains_key("z"));
    assert_eq!(v.get("s").and_then(Value::as_i64), None);
    let kinds: Vec<&str> = ["s", "n", "b", "a", "o", "z"]
        .iter()
        .map(|k| v.get(k).unwrap().kind())
        .collect();
    assert_eq!(
        kinds,
        ["string", "number", "boolean", "array", "object", "null"]
    );
}

fn nested(open: &str, close: &str, depth: usize) -> String {
    format!("{}0{}", open.repeat(depth), close.repeat(depth))
}

#[test]
fn nesting_is_limited() {
    let limit = DEFAULT_MAX_DEPTH;
    assert!(parse(&nested("[", "]", limit)).is_ok());
    let e = err(&nested("[", "]", limit + 1));
    assert!(e.message.contains("deeper"), "{e}");
    let objects = |depth: usize| format!("{}0{}", "{\"a\":".repeat(depth), "}".repeat(depth));
    assert!(parse(&objects(limit)).is_ok());
    assert!(parse(&objects(limit + 1)).is_err());
    // Far beyond any stack, and unterminated: an error, not an overflow.
    assert!(parse(&"[".repeat(1_000_000)).is_err());
    assert!(parse(&"{\"a\":".repeat(1_000_000)).is_err());
    assert!(parse(&"[".repeat(limit)).is_err());
    // The limit is an option.
    let shallow = Options {
        max_depth: 2,
        ..Options::default()
    };
    assert!(parse_with(b"[[1]]", shallow).is_ok());
    assert!(parse_with(b"[[[1]]]", shallow).is_err());
    let none = Options {
        max_depth: 0,
        ..Options::default()
    };
    assert!(parse_with(b"1", none).is_ok());
    assert!(parse_with(b"[]", none).is_err());
}

const SAMPLE: &str = "{\"name\":\"sample \\\"q\\\" \\u00e9\\ud83d\\ude00 é😀\",\"n\":[0,-1,9223372036854775807,-9223372036854775808,1.5,-2.5e-3,1e300,-0.0,-0],\"t\":true,\"f\":false,\"z\":null,\"o\":{\"a\":[],\"b\":{},\"c\":[{\"d\":\"e\"}]},\"s\":\"a\\nb\\tc\\\\d\\/e\\b\\f\\r\"}";

#[test]
fn every_truncation_is_an_error() {
    let bytes = SAMPLE.as_bytes();
    assert!(parse_bytes(bytes).is_ok());
    for len in 0..bytes.len() {
        // Every proper prefix of an object is invalid, at any byte, even in
        // the middle of a multi-byte character.
        let result = parse_bytes(&bytes[..len]);
        assert!(result.is_err(), "prefix of {len} bytes parsed: {result:?}");
    }
    // Truncated numbers and literals at top level, where a prefix can be a
    // valid number on its own.
    for text in [
        "tru",
        "fals",
        "nu",
        "-",
        "1e",
        "1e+",
        "1.",
        "\"\\u00",
        "\"\\ud83d\\u",
    ] {
        assert!(parse(text).is_err(), "{text:?}");
    }
}

const SPICE: &[u8] = b"{}[]\",:\\-+.eE0aTrue\x00\x7f\xff";

fn mutate(rng: &mut Rng, base: &[u8]) -> Vec<u8> {
    let mut v = base.to_vec();
    for _ in 0..=rng.below(4) {
        if v.is_empty() {
            break;
        }
        let at = rng.below(v.len() as u64) as usize;
        match rng.below(4) {
            0 => v[at] = rng.below(256) as u8,
            1 => {
                v.remove(at);
            }
            2 => v.insert(at, SPICE[rng.below(SPICE.len() as u64) as usize]),
            _ => {
                let end = (at + rng.below(8) as usize).min(v.len());
                v.truncate(end.max(1));
            }
        }
    }
    v
}

#[test]
fn arbitrary_bytes_never_panic() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..20_000 {
        let mut input = mutate(&mut rng, SAMPLE.as_bytes());
        let _ = parse_bytes(&input);
        // Pure noise as well.
        let len = rng.below(64) as usize;
        input.clear();
        input.extend((0..len).map(|_| rng.below(256) as u8));
        let _ = parse_bytes(&input);
    }
    // Noise built from JSON's own alphabet reaches deeper states.
    let alphabet = b"{}[]\",:\\ \n-+.eE0123456789truefalsn\xc3\xa9u";
    for _ in 0..20_000 {
        let len = rng.below(48) as usize;
        let input: Vec<u8> = (0..len)
            .map(|_| alphabet[rng.below(alphabet.len() as u64) as usize])
            .collect();
        let _ = parse_bytes(&input);
    }
}

fn random_string(rng: &mut Rng) -> String {
    const POOL: &[char] = &[
        'a',
        'Z',
        '0',
        ' ',
        '"',
        '\\',
        '/',
        '\n',
        '\t',
        '\r',
        '\u{0}',
        '\u{1f}',
        '\u{7f}',
        'é',
        '€',
        '\u{fffd}',
        '😀',
        '\u{10ffff}',
        '\u{ffff}',
        '\u{d7ff}',
        '\u{e000}',
    ];
    (0..rng.below(8))
        .map(|_| POOL[rng.below(POOL.len() as u64) as usize])
        .collect()
}

fn random_value(rng: &mut Rng, depth: usize) -> Value {
    let kinds = if depth >= 4 { 6 } else { 8 };
    match rng.below(kinds) {
        0 => Value::Null,
        1 => Value::Bool(rng.below(2) == 0),
        2 => {
            let edge = [
                0,
                1,
                -1,
                i64::MAX,
                i64::MIN,
                i64::from(i32::MAX),
                1 << 53,
                (1 << 53) + 1,
            ];
            Value::Number(match rng.below(3) {
                0 => Number::Int(edge[rng.below(edge.len() as u64) as usize]),
                _ => Number::Int(rng.next() as i64),
            })
        }
        3 => {
            let double = loop {
                let candidate = f64::from_bits(rng.next());
                if candidate.is_finite() {
                    break candidate;
                }
            };
            // Whole floats like 1e300 write as "1e300": still a float.
            Value::Number(Number::Float(Float {
                double,
                single: double as f32,
                text: None,
            }))
        }
        4 | 5 => Value::String(random_string(rng)),
        6 => Value::Array(
            (0..rng.below(5))
                .map(|_| random_value(rng, depth + 1))
                .collect(),
        ),
        _ => {
            let mut o = Object::new();
            for _ in 0..rng.below(5) {
                o.insert(random_string(rng), random_value(rng, depth + 1));
            }
            Value::Object(o)
        }
    }
}

/// The reader's own reading of a float's `single`: the correctly rounded
/// f32 of the written text, which for a finite double is not always
/// `double as f32`, so normalize it the way the parser derives it.
fn normalize(v: &mut Value) {
    match v {
        Value::Number(Number::Float(f)) => {
            let text = format!("{:?}", f.double);
            f.single = text.parse().unwrap();
        }
        Value::Array(items) => items.iter_mut().for_each(normalize),
        Value::Object(o) => o.entries.iter_mut().for_each(|(_, v)| normalize(v)),
        _ => {}
    }
}

#[test]
fn random_values_round_trip() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for round in 0..3000 {
        let mut value = random_value(&mut rng, 0);
        normalize(&mut value);
        let text = value.to_json();
        assert!(
            text.is_ascii(),
            "round {round}: the writer emits ASCII only"
        );
        let parsed = parse(&text).unwrap_or_else(|e| panic!("round {round}: {text}: {e}"));
        assert_eq!(parsed, value, "round {round}: {text}");
        assert_eq!(parsed.to_json(), text, "round {round}");
    }
}

#[test]
fn writer_quotes_like_the_drivers() {
    assert_eq!(quoted(""), "\"\"");
    assert_eq!(quoted("abc"), "\"abc\"");
    assert_eq!(quoted("a\"b\\c"), r#""a\"b\\c""#);
    assert_eq!(
        quoted("\n\t\r\u{8}\u{c}\0\u{1f}"),
        r#""\u000a\u0009\u000d\u0008\u000c\u0000\u001f""#
    );
    assert_eq!(quoted("/"), "\"/\"");
    assert_eq!(quoted("~\u{7f}"), r#""~\u007f""#);
    assert_eq!(quoted("é€"), r#""\u00e9\u20ac""#);
    // Outside the BMP: the UTF-16 surrogate pair, in lower-case hex.
    assert_eq!(quoted("😀"), r#""\ud83d\ude00""#);
    assert_eq!(quoted("\u{10ffff}"), r#""\udbff\udfff""#);
    assert_eq!(quoted("\u{10000}"), r#""\ud800\udc00""#);
    assert_eq!(
        quoted("\u{ffff}\u{e000}\u{d7ff}"),
        r#""\uffff\ue000\ud7ff""#
    );
    // The whole printable ASCII range is written as itself.
    let ascii: String = (0x20u8..0x7f)
        .filter(|&b| b != b'"' && b != b'\\')
        .map(char::from)
        .collect();
    assert_eq!(quoted(&ascii), format!("\"{ascii}\""));
}

#[test]
fn key_tuples() {
    let options = Options {
        float_text: true,
        ..Options::default()
    };
    let keys = parse_with(
        r#"[[1,"a b"],["\u00e9\"\\",true,false],[-0,1.0,3.4028235e+38,1e2,-9223372036854775808],["😀"],[]]"#
            .as_bytes(),
        options,
    )
    .unwrap();
    let lines: Vec<String> = keys
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            let mut out = String::new();
            write_key_tuple(&mut out, k.as_array().unwrap());
            out
        })
        .collect();
    assert_eq!(
        lines,
        [
            r#"[1,"a b"]"#,
            r#"["\u00e9\"\\",true,false]"#,
            "[-0,1.0,3.4028235e+38,1e2,-9223372036854775808]",
            r#"["\ud83d\ude00"]"#,
            "[]",
        ]
    );
}

#[test]
fn line_reader() {
    let text = "{\"a\":1}\n\n  \r\n[1,2]\r\n\"x\"\n7";
    let mut lines = JsonLines::new(Cursor::new(text));
    assert_eq!(lines.next().unwrap().unwrap().to_json(), "{\"a\":1}");
    assert_eq!(lines.line(), 1);
    assert_eq!(lines.next().unwrap().unwrap().to_json(), "[1,2]");
    assert_eq!(lines.line(), 4);
    assert_eq!(lines.next().unwrap().unwrap().to_json(), "\"x\"");
    assert_eq!(lines.next().unwrap().unwrap().to_json(), "7");
    assert!(lines.next().is_none());
    assert!(lines.next().is_none());

    // An error names its line and the reader carries on with the next one.
    let mut lines = JsonLines::new(Cursor::new("1\n[1,x]\n3\n"));
    assert!(lines.next().unwrap().is_ok());
    match lines.next().unwrap() {
        Err(LinesError::Json { line, error }) => {
            assert_eq!(line, 2);
            assert_eq!(error.line, 1, "the line within the line");
            assert!(error.message.contains("unexpected character"), "{error}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(lines.next().unwrap().unwrap().as_i64(), Some(3));
    let message = JsonLines::new(Cursor::new("\n\nx"))
        .next()
        .unwrap()
        .unwrap_err()
        .to_string();
    assert!(
        message.starts_with("line 3: json: unexpected character 'x'"),
        "{message}"
    );

    // A line may be far longer than any buffer, and values stream one by one.
    let long = format!("[{}]\n[0]\n", "1,".repeat(500_000) + "1");
    let counts: Vec<usize> =
        JsonLines::new(std::io::BufReader::with_capacity(16, Cursor::new(long)))
            .map(|v| v.unwrap().as_array().unwrap().len())
            .collect();
    assert_eq!(counts, [500_001, 1]);

    // Options apply to every line.
    let options = Options {
        max_depth: 1,
        ..Options::default()
    };
    let mut lines = JsonLines::with_options(Cursor::new("[1]\n[[1]]\n"), options);
    assert!(lines.next().unwrap().is_ok());
    assert!(lines.next().unwrap().is_err());

    // An I/O error ends the iteration.
    struct Broken;
    impl io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("disk gone"))
        }
    }
    let mut lines = JsonLines::new(io::BufReader::new(Broken));
    let e = lines.next().unwrap().unwrap_err();
    assert!(matches!(e, LinesError::Io(_)));
    assert!(e.to_string().contains("disk gone"));
    assert!(lines.next().is_none());
}

#[test]
fn reads_a_large_document_quickly_enough() {
    // 50 000 lines in well under the time a debug build needs for a
    // million allocations: a smoke test that nothing is quadratic.
    let line = r#"{"type":"Movie","data":{"id":123456789012,"title":"A title with \u00e9 and text","rating":4.25,"tags":["a","b","c"],"nested":{"x":1,"y":null}}}"#;
    let text = format!("{line}\n").repeat(50_000);
    let count = JsonLines::new(Cursor::new(text))
        .map(|v| v.unwrap())
        .count();
    assert_eq!(count, 50_000);
}
