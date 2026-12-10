// SPDX-License-Identifier: Apache-2.0

package com.shadow.hollow.parity;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Dependency-free JSON reader/writer, sufficient for the parity protocol.
 *
 * <p>Objects parse to {@link LinkedHashMap}, arrays to {@link ArrayList}, strings to
 * {@link String}, literals to {@link Boolean} / {@code null}, and numbers to {@link Num}
 * (which keeps the raw token so integers and floats round-trip exactly).
 */
final class Json {
    private Json() {}

    /** A JSON number, kept as its source token. */
    static final class Num {
        final String raw;

        Num(String raw) {
            this.raw = raw;
        }

        long asLong() {
            return Long.parseLong(raw);
        }

        @Override
        public String toString() {
            return raw;
        }
    }

    static Object parse(String text) {
        Parser p = new Parser(text);
        p.skipWs();
        Object v = p.value();
        p.skipWs();
        if (p.pos != text.length()) {
            throw p.err("trailing data");
        }
        return v;
    }

    @SuppressWarnings("unchecked")
    static Map<String, Object> object(Object v) {
        return (Map<String, Object>) v;
    }

    @SuppressWarnings("unchecked")
    static List<Object> array(Object v) {
        return (List<Object>) v;
    }

    private static final class Parser {
        final String s;
        int pos;

        Parser(String s) {
            this.s = s;
        }

        IllegalArgumentException err(String msg) {
            return new IllegalArgumentException("json: " + msg + " at offset " + pos);
        }

        void skipWs() {
            while (pos < s.length()) {
                char c = s.charAt(pos);
                if (c == ' ' || c == '\n' || c == '\r' || c == '\t') {
                    pos++;
                } else {
                    break;
                }
            }
        }

        Object value() {
            if (pos >= s.length()) {
                throw err("unexpected end");
            }
            char c = s.charAt(pos);
            switch (c) {
                case '{':
                    return obj();
                case '[':
                    return arr();
                case '"':
                    return str();
                case 't':
                    expect("true");
                    return Boolean.TRUE;
                case 'f':
                    expect("false");
                    return Boolean.FALSE;
                case 'n':
                    expect("null");
                    return null;
                default:
                    return num();
            }
        }

        void expect(String lit) {
            if (!s.startsWith(lit, pos)) {
                throw err("expected " + lit);
            }
            pos += lit.length();
        }

        Map<String, Object> obj() {
            Map<String, Object> out = new LinkedHashMap<>();
            pos++;
            skipWs();
            if (s.charAt(pos) == '}') {
                pos++;
                return out;
            }
            while (true) {
                skipWs();
                if (s.charAt(pos) != '"') {
                    throw err("expected object key");
                }
                String key = str();
                skipWs();
                if (s.charAt(pos) != ':') {
                    throw err("expected ':'");
                }
                pos++;
                skipWs();
                out.put(key, value());
                skipWs();
                char c = s.charAt(pos++);
                if (c == '}') {
                    return out;
                }
                if (c != ',') {
                    throw err("expected ',' or '}'");
                }
            }
        }

        List<Object> arr() {
            List<Object> out = new ArrayList<>();
            pos++;
            skipWs();
            if (s.charAt(pos) == ']') {
                pos++;
                return out;
            }
            while (true) {
                skipWs();
                out.add(value());
                skipWs();
                char c = s.charAt(pos++);
                if (c == ']') {
                    return out;
                }
                if (c != ',') {
                    throw err("expected ',' or ']'");
                }
            }
        }

        String str() {
            pos++;
            StringBuilder sb = null;
            int start = pos;
            while (true) {
                if (pos >= s.length()) {
                    throw err("unterminated string");
                }
                char c = s.charAt(pos);
                if (c == '"') {
                    String out = sb == null ? s.substring(start, pos) : sb.append(s, start, pos).toString();
                    pos++;
                    return out;
                }
                if (c == '\\') {
                    if (sb == null) {
                        sb = new StringBuilder();
                    }
                    sb.append(s, start, pos);
                    pos++;
                    char e = s.charAt(pos++);
                    switch (e) {
                        case 'n':
                            sb.append('\n');
                            break;
                        case 't':
                            sb.append('\t');
                            break;
                        case 'r':
                            sb.append('\r');
                            break;
                        case 'b':
                            sb.append('\b');
                            break;
                        case 'f':
                            sb.append('\f');
                            break;
                        case 'u':
                            sb.append((char) Integer.parseInt(s.substring(pos, pos + 4), 16));
                            pos += 4;
                            break;
                        default:
                            sb.append(e);
                    }
                    start = pos;
                    continue;
                }
                pos++;
            }
        }

        Num num() {
            int start = pos;
            while (pos < s.length()) {
                char c = s.charAt(pos);
                if ((c >= '0' && c <= '9') || c == '-' || c == '+' || c == '.' || c == 'e' || c == 'E') {
                    pos++;
                } else {
                    break;
                }
            }
            if (start == pos) {
                throw err("unexpected character '" + s.charAt(pos) + "'");
            }
            return new Num(s.substring(start, pos));
        }
    }

    /**
     * Appends {@code value} as a quoted string in which every character outside printable ASCII is
     * written as a {@code \\uXXXX} UTF-16 code unit escape. The result is pure ASCII, so byte order
     * and Java string order agree, and unpaired surrogates survive.
     */
    static void quote(StringBuilder sb, String value) {
        sb.append('"');
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if (c == '"' || c == '\\') {
                sb.append('\\').append(c);
            } else if (c >= 0x20 && c < 0x7f) {
                sb.append(c);
            } else {
                sb.append("\\u");
                String hex = Integer.toHexString(c);
                for (int pad = hex.length(); pad < 4; pad++) {
                    sb.append('0');
                }
                sb.append(hex);
            }
        }
        sb.append('"');
    }

    /**
     * Canonical text of a parsed value: object keys sorted, null members dropped. Two scenario
     * records are the same record exactly when their canonical texts are equal.
     */
    static String canonical(Object v) {
        StringBuilder sb = new StringBuilder();
        canonical(sb, v);
        return sb.toString();
    }

    private static void canonical(StringBuilder sb, Object v) {
        if (v instanceof Map) {
            sb.append('{');
            boolean first = true;
            for (Map.Entry<String, Object> e : new java.util.TreeMap<>(object(v)).entrySet()) {
                if (e.getValue() == null) {
                    continue;
                }
                if (!first) {
                    sb.append(',');
                }
                first = false;
                quote(sb, e.getKey());
                sb.append(':');
                canonical(sb, e.getValue());
            }
            sb.append('}');
        } else if (v instanceof List) {
            sb.append('[');
            boolean first = true;
            for (Object e : array(v)) {
                if (!first) {
                    sb.append(',');
                }
                first = false;
                canonical(sb, e);
            }
            sb.append(']');
        } else if (v instanceof String) {
            quote(sb, (String) v);
        } else {
            sb.append(v);
        }
    }

    static String quote(String value) {
        StringBuilder sb = new StringBuilder(value.length() + 2);
        quote(sb, value);
        return sb.toString();
    }
}
