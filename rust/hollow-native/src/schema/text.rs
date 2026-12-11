// SPDX-License-Identifier: Apache-2.0

//! The schema language: parsing (Java's `HollowSchemaParser`) and writing
//! (Java's `HollowSchema.toString`).
//!
//! Java tokenizes schema text with `java.io.StreamTokenizer`, and the lexer
//! here follows its rules, so that the same documents parse the same way:
//!
//! - characters up to and including the space are whitespace;
//! - a word starts with an ASCII letter, `_` or any character from U+00A0
//!   up, and continues with those, ASCII digits, `.` and `-`;
//! - a token starting with a digit, `.` or `-` followed by one of those is a
//!   number, never a word, so names cannot start with a digit;
//! - `/*` starts a comment to the next `*/`, and any other `/` a comment to
//!   the end of the line (`/` is `StreamTokenizer`'s comment character);
//! - `"` and `'` start a quoted string, which is never a word.

use std::fmt;
use std::iter::Peekable;
use std::str::{Chars, FromStr};

use super::{
    Field, FieldType, ListSchema, MapSchema, ObjectSchema, Schema, SchemaError, SetSchema,
};

impl Schema {
    /// Parses one schema in the schema language. The text must hold exactly
    /// one declaration.
    ///
    /// ```
    /// use hollow_native::schema::{Schema, SchemaKind};
    ///
    /// let set: Schema = Schema::parse("ActorSet Set<Actor> @HashKey(actorId);")?;
    /// assert_eq!(set.kind(), SchemaKind::Set);
    /// assert_eq!(set.to_string(), "ActorSet Set<Actor> @HashKey(actorId);");
    ///
    /// let err = Schema::parse("Movie {\n\tlong id\n}").unwrap_err();
    /// assert_eq!((err.line(), err.column()), (3, 1));
    /// assert_eq!(err.to_string(), "line 3, column 1: expected ';', found '}'");
    /// # Ok::<(), hollow_native::schema::ParseError>(())
    /// ```
    pub fn parse(text: &str) -> Result<Schema, ParseError> {
        let mut parser = Parser::new(text);
        let token = parser.next();
        let TokenKind::Word(name) = token.kind else {
            return Err(parser.unexpected(&token, "a type name"));
        };
        let schema = parser.declaration(name, token.at)?;
        let end = parser.next();
        if end.kind != TokenKind::End {
            return Err(parser.unexpected(&end, "end of input"));
        }
        Ok(schema)
    }
}

impl FromStr for Schema {
    type Err = ParseError;

    /// Parses one schema, as [`Schema::parse`] does.
    fn from_str(text: &str) -> Result<Schema, ParseError> {
        Schema::parse(text)
    }
}

/// Parses every schema of a document in the schema language, in declaration
/// order (Java's `HollowSchemaParser.parseCollectionOfSchemas`).
///
/// As in Java, tokens between declarations that cannot start one, such as a
/// `;` after the closing brace of an object, are skipped. The types that
/// schemas refer to need not be declared. Names are words (letters,
/// digits, `_` and characters from U+00A0 on): a schema whose names hold
/// spaces or ASCII punctuation (which binary schemas may) is written by
/// [`Schema`]'s `Display` but does not parse back, as in Java.
pub fn parse_all(text: &str) -> Result<Vec<Schema>, ParseError> {
    let mut parser = Parser::new(text);
    let mut schemas = Vec::new();
    loop {
        let token = parser.next();
        match token.kind {
            TokenKind::End => return Ok(schemas),
            TokenKind::Word(name) => schemas.push(parser.declaration(name, token.at)?),
            _ => {}
        }
    }
}

/// A syntax error in schema text, or a schema the text declares that is not
/// well formed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    at: Position,
    kind: ParseErrorKind,
}

impl ParseError {
    /// The line of the error, counting from 1.
    pub fn line(&self) -> usize {
        self.at.line
    }

    /// The column of the error in characters, counting from 1.
    pub fn column(&self) -> usize {
        self.at.column
    }

    /// What is wrong.
    pub fn kind(&self) -> &ParseErrorKind {
        &self.kind
    }
}

/// What is wrong in schema text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParseErrorKind {
    /// A token is not what the grammar allows there.
    Expected {
        /// What the grammar allows, such as `"';'"` or `"a field name"`.
        expected: &'static str,
        /// The token found instead, such as `"'}'"` or `"end of input"`.
        found: String,
    },
    /// The declaration is well formed text, but the schema it declares is
    /// not valid. The error's position is the start of the declaration.
    Invalid(SchemaError),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}, column {}: ", self.at.line, self.at.column)?;
        match &self.kind {
            ParseErrorKind::Expected { expected, found } => {
                write!(f, "expected {expected}, found {found}")
            }
            ParseErrorKind::Invalid(_) => f.write_str("invalid schema"),
        }
    }
}

impl std::error::Error for ParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            ParseErrorKind::Invalid(err) => Some(err),
            ParseErrorKind::Expected { .. } => None,
        }
    }
}

impl fmt::Display for Schema {
    /// Writes the schema in the schema language, exactly as Java's
    /// `HollowSchema.toString` does: an object over several lines with a tab
    /// before each field, a collection on one line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Schema::Object(s) => s.fmt(f),
            Schema::List(s) => s.fmt(f),
            Schema::Set(s) => s.fmt(f),
            Schema::Map(s) => s.fmt(f),
        }
    }
}

impl fmt::Display for ObjectSchema {
    /// Writes the schema as [`Schema`]'s `Display` does.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())?;
        write_key(f, "PrimaryKey", self.primary_key())?;
        f.write_str(" {\n")?;
        for field in self.fields() {
            writeln!(f, "\t{} {};", field.field_type(), field.name())?;
        }
        f.write_str("}")
    }
}

impl fmt::Display for ListSchema {
    /// Writes the schema as [`Schema`]'s `Display` does.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} List<{}>;", self.name(), self.element_type())
    }
}

impl fmt::Display for SetSchema {
    /// Writes the schema as [`Schema`]'s `Display` does.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} Set<{}>", self.name(), self.element_type())?;
        write_key(f, "HashKey", self.hash_key())?;
        f.write_str(";")
    }
}

impl fmt::Display for MapSchema {
    /// Writes the schema as [`Schema`]'s `Display` does. Java writes no
    /// space after the comma.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} Map<{},{}>",
            self.name(),
            self.key_type(),
            self.value_type()
        )?;
        write_key(f, "HashKey", self.hash_key())?;
        f.write_str(";")
    }
}

fn write_key(
    f: &mut fmt::Formatter<'_>,
    annotation: &str,
    paths: Option<&[String]>,
) -> fmt::Result {
    if let Some(paths) = paths {
        write!(f, " @{annotation}({})", paths.join(", "))?;
    }
    Ok(())
}

/// A place in the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Position {
    line: usize,
    column: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum TokenKind {
    Word(String),
    Symbol(char),
    Number,
    Quoted,
    End,
}

struct Token {
    kind: TokenKind,
    at: Position,
}

impl Token {
    fn is_symbol(&self, c: char) -> bool {
        self.kind == TokenKind::Symbol(c)
    }
}

fn is_word_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c >= '\u{a0}'
}

fn is_word_char(c: char) -> bool {
    is_word_start(c) || c.is_ascii_digit() || c == '.' || c == '-'
}

fn is_number_char(c: char) -> bool {
    c.is_ascii_digit() || c == '.'
}

struct Lexer<'a> {
    chars: Peekable<Chars<'a>>,
    at: Position,
}

impl Lexer<'_> {
    fn peek(&mut self) -> Option<char> {
        self.chars.peek().copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.chars.next()?;
        if c == '\n' {
            self.at.line += 1;
            self.at.column = 1;
        } else {
            self.at.column += 1;
        }
        Some(c)
    }

    fn bump_while(&mut self, mut pred: impl FnMut(char) -> bool) {
        while self.peek().is_some_and(&mut pred) {
            self.bump();
        }
    }

    fn next_token(&mut self) -> Token {
        loop {
            let at = self.at;
            let token = |kind| Token { kind, at };
            let Some(c) = self.bump() else {
                return token(TokenKind::End);
            };
            match c {
                ..=' ' => {}
                '/' => {
                    if self.peek() == Some('*') {
                        self.bump();
                        let mut star = false;
                        while let Some(c) = self.bump() {
                            if star && c == '/' {
                                break;
                            }
                            star = c == '*';
                        }
                    } else {
                        self.bump_while(|c| c != '\n');
                    }
                }
                c if is_word_start(c) => {
                    let mut word = String::from(c);
                    while let Some(c) = self.peek().filter(|&c| is_word_char(c)) {
                        word.push(c);
                        self.bump();
                    }
                    return token(TokenKind::Word(word));
                }
                '-' if !self.peek().is_some_and(is_number_char) => {
                    return token(TokenKind::Symbol('-'));
                }
                '-' | '.' | '0'..='9' => {
                    let mut seen_dot = c == '.';
                    while let Some(c) = self.peek().filter(|&c| is_number_char(c)) {
                        if c == '.' {
                            if seen_dot {
                                break;
                            }
                            seen_dot = true;
                        }
                        self.bump();
                    }
                    return token(TokenKind::Number);
                }
                '"' | '\'' => {
                    let quote = c;
                    while let Some(c) = self.peek().filter(|&c| c != '\n' && c != '\r') {
                        self.bump();
                        if c == quote {
                            break;
                        }
                        if c == '\\' && self.peek().is_some_and(|c| c != '\n' && c != '\r') {
                            self.bump();
                        }
                    }
                    return token(TokenKind::Quoted);
                }
                c => return token(TokenKind::Symbol(c)),
            }
        }
    }
}

struct Parser<'a> {
    lexer: Lexer<'a>,
    peeked: Option<Token>,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Parser {
            lexer: Lexer {
                chars: text.chars().peekable(),
                at: Position { line: 1, column: 1 },
            },
            peeked: None,
        }
    }

    fn next(&mut self) -> Token {
        self.peeked
            .take()
            .unwrap_or_else(|| self.lexer.next_token())
    }

    fn peek(&mut self) -> &Token {
        self.peeked.get_or_insert_with(|| self.lexer.next_token())
    }

    fn unexpected(&self, token: &Token, expected: &'static str) -> ParseError {
        let found = match &token.kind {
            TokenKind::Word(word) => format!("\"{word}\""),
            TokenKind::Symbol(c) => format!("'{c}'"),
            TokenKind::Number => "a number".to_owned(),
            TokenKind::Quoted => "a quoted string".to_owned(),
            TokenKind::End => "end of input".to_owned(),
        };
        ParseError {
            at: token.at,
            kind: ParseErrorKind::Expected { expected, found },
        }
    }

    fn word(&mut self, expected: &'static str) -> Result<String, ParseError> {
        let token = self.next();
        match token.kind {
            TokenKind::Word(word) => Ok(word),
            _ => Err(self.unexpected(&token, expected)),
        }
    }

    /// Consumes the symbol `c`; `expected` is how an error names it.
    fn symbol(&mut self, c: char, expected: &'static str) -> Result<(), ParseError> {
        let token = self.next();
        if token.is_symbol(c) {
            Ok(())
        } else {
            Err(self.unexpected(&token, expected))
        }
    }

    /// Parses the rest of a declaration after the type's name, which is at
    /// `at`.
    fn declaration(&mut self, name: String, at: Position) -> Result<Schema, ParseError> {
        let kind = match &self.peek().kind {
            TokenKind::Word(word) => Some(word.clone()),
            _ => None,
        };
        let schema = match kind.as_deref() {
            None => self.object(name),
            Some("List") => {
                self.next();
                self.list(name)
            }
            Some("Set") => {
                self.next();
                self.set(name)
            }
            Some("Map") => {
                self.next();
                self.map(name)
            }
            Some(_) => {
                let token = self.next();
                return Err(self.unexpected(&token, "'{', 'List', 'Set' or 'Map'"));
            }
        }?;
        schema.map_err(|err| ParseError {
            at,
            kind: ParseErrorKind::Invalid(err),
        })
    }

    fn object(&mut self, name: String) -> Result<Result<Schema, SchemaError>, ParseError> {
        let primary_key = self.key_paths("PrimaryKey", "'PrimaryKey' after '@'")?;
        self.symbol('{', "'{'")?;
        let mut fields = Vec::new();
        loop {
            let token = self.next();
            match token.kind {
                TokenKind::Symbol('}') => break,
                TokenKind::Word(type_name) => {
                    let field_name = self.word("a field name")?;
                    self.symbol(';', "';'")?;
                    fields.push(Field::new(field_name, FieldType::from_text(&type_name)));
                }
                _ => return Err(self.unexpected(&token, "a field type or '}'")),
            }
        }
        Ok(ObjectSchema::from_parts(name, fields, primary_key).map(Schema::from))
    }

    fn list(&mut self, name: String) -> Result<Result<Schema, SchemaError>, ParseError> {
        self.symbol('<', "'<'")?;
        let element = self.word("an element type")?;
        self.symbol('>', "'>'")?;
        self.symbol(';', "';'")?;
        Ok(ListSchema::new(name, element).map(Schema::from))
    }

    fn set(&mut self, name: String) -> Result<Result<Schema, SchemaError>, ParseError> {
        self.symbol('<', "'<'")?;
        let element = self.word("an element type")?;
        self.symbol('>', "'>'")?;
        let hash_key = self.key_paths("HashKey", "'HashKey' after '@'")?;
        self.symbol(';', "';'")?;
        Ok(SetSchema::from_parts(name, element, hash_key).map(Schema::from))
    }

    fn map(&mut self, name: String) -> Result<Result<Schema, SchemaError>, ParseError> {
        self.symbol('<', "'<'")?;
        let key = self.word("a key type")?;
        self.symbol(',', "','")?;
        let value = self.word("a value type")?;
        self.symbol('>', "'>'")?;
        let hash_key = self.key_paths("HashKey", "'HashKey' after '@'")?;
        self.symbol(';', "';'")?;
        Ok(MapSchema::from_parts(name, key, value, hash_key).map(Schema::from))
    }

    /// Parses an optional `@annotation(path, ...)`; no annotation and an
    /// empty list both give no paths. As in Java, a comma may follow the
    /// last path.
    fn key_paths(
        &mut self,
        annotation: &str,
        expected: &'static str,
    ) -> Result<Vec<String>, ParseError> {
        if !self.peek().is_symbol('@') {
            return Ok(Vec::new());
        }
        self.next();
        let token = self.next();
        if token.kind != TokenKind::Word(annotation.to_owned()) {
            return Err(self.unexpected(&token, expected));
        }
        self.symbol('(', "'('")?;
        let mut paths = Vec::new();
        loop {
            if self.peek().is_symbol(')') {
                self.next();
                return Ok(paths);
            }
            paths.push(self.word("a field path")?);
            let token = self.next();
            match token.kind {
                TokenKind::Symbol(',') => {}
                TokenKind::Symbol(')') => return Ok(paths),
                _ => return Err(self.unexpected(&token, "',' or ')'")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::generator;
    use crate::test_util::Rng;

    fn round_trip(text: &str) {
        let schema = Schema::parse(text).unwrap_or_else(|err| panic!("{text:?}: {err}"));
        assert_eq!(schema.to_string(), text);
    }

    /// Text as Java's HollowSchema.toString writes it parses back to itself.
    #[test]
    fn java_text_round_trips() {
        round_trip("Movie @PrimaryKey(id) {\n\tlong id;\n\tstring title;\n\tPerson director;\n}");
        round_trip("Movie @PrimaryKey(id, title.value) {\n\tlong id;\n\tString title;\n}");
        round_trip("Empty {\n}");
        round_trip("MovieList List<Movie>;");
        round_trip("MovieSet Set<Movie>;");
        round_trip("MovieSet Set<Movie> @HashKey(id);");
        round_trip("MovieMap Map<String,Movie> @HashKey(id);");
        round_trip("MovieMap Map<String,Movie>;");
    }

    /// Java's parser matches field types case-sensitively: "String" and
    /// "Int" are references. Go once lower-cased them, which turned a
    /// reference to the type String into a string field.
    #[test]
    fn field_types_are_case_sensitive() {
        let schema = Schema::parse(
            "Movie { String title; string name; Int count; int n; Bytes b; bytes raw; }",
        )
        .unwrap();
        let Schema::Object(movie) = schema else {
            panic!("not an object")
        };
        let types: Vec<&FieldType> = movie.fields().iter().map(Field::field_type).collect();
        assert_eq!(
            types,
            [
                &FieldType::Reference("String".into()),
                &FieldType::String,
                &FieldType::Reference("Int".into()),
                &FieldType::Int,
                &FieldType::Reference("Bytes".into()),
                &FieldType::Bytes,
            ]
        );
    }

    #[test]
    fn parse_all_skips_comments_and_separators() {
        let schemas = parse_all(
            "// comment\nMovie @PrimaryKey(id, title.value) { long id; String title; };\n\
             /* block\n comment */ String { string value; }\n;MovieList List<Movie>; 42 \"quoted\" ;",
        )
        .unwrap();
        let names: Vec<&str> = schemas.iter().map(Schema::name).collect();
        assert_eq!(names, ["Movie", "String", "MovieList"]);
        let Schema::Object(movie) = &schemas[0] else {
            panic!("not an object")
        };
        assert_eq!(
            movie.primary_key(),
            Some(&["id".to_owned(), "title.value".to_owned()][..])
        );
        assert_eq!(parse_all("").unwrap(), []);
        assert_eq!(parse_all(" ; // nothing").unwrap(), []);
    }

    /// The token rules of Java's StreamTokenizer.
    #[test]
    fn words_follow_java_tokenizer() {
        // '.', '-' and digits continue a word; letters above U+00A0 start one.
        let schema = Schema::parse("Café-2 { a.b-c x9; }").unwrap();
        assert_eq!(schema.to_string(), "Café-2 {\n\ta.b-c x9;\n}");
        // A token starting with a digit is a number, not a name.
        assert_eq!(
            Schema::parse("Movie { int 1x; }").unwrap_err().kind(),
            &ParseErrorKind::Expected {
                expected: "a field name",
                found: "a number".into()
            }
        );
        // A lone '/' comments out the rest of the line.
        assert_eq!(
            Schema::parse("L List<A>; / trailing").unwrap().to_string(),
            "L List<A>;"
        );
        assert_eq!(
            Schema::parse("L /* a */ List</**/A>;/*")
                .unwrap()
                .to_string(),
            "L List<A>;"
        );
    }

    #[test]
    fn errors_say_where_and_what() {
        let cases: &[(&str, (usize, usize), &str)] = &[
            ("", (1, 1), "expected a type name, found end of input"),
            ("Movie", (1, 6), "expected '{', found end of input"),
            (
                "Movie Foo<A>;",
                (1, 7),
                "expected '{', 'List', 'Set' or 'Map', found \"Foo\"",
            ),
            ("Movie {\n  long id\n}", (3, 1), "expected ';', found '}'"),
            (
                "Movie { long; }",
                (1, 13),
                "expected a field name, found ';'",
            ),
            (
                "Movie { long id; ",
                (1, 18),
                "expected a field type or '}', found end of input",
            ),
            (
                "Movie @HashKey(id) { }",
                (1, 8),
                "expected 'PrimaryKey' after '@', found \"HashKey\"",
            ),
            (
                "S Set<A> @PrimaryKey(id);",
                (1, 11),
                "expected 'HashKey' after '@', found \"PrimaryKey\"",
            ),
            (
                "S Set<A> @HashKey(a b);",
                (1, 21),
                "expected ',' or ')', found \"b\"",
            ),
            ("M Map<A B>;", (1, 9), "expected ',', found \"B\""),
            (
                "L List<A>; L List<A>;",
                (1, 12),
                "expected end of input, found \"L\"",
            ),
            (
                "\n\n  Movie { long id; int id; }",
                (3, 3),
                // The schema's own error is the source.
                "invalid schema: object schema Movie has two fields named id",
            ),
        ];
        for &(text, (line, column), message) in cases {
            let err = Schema::parse(text).expect_err(text);
            assert_eq!(
                (err.line(), err.column()),
                (line, column),
                "{text:?}: {err}"
            );
            let source = std::error::Error::source(&err).map(|e| format!(": {e}"));
            assert_eq!(
                format!("{err}{}", source.unwrap_or_default()),
                format!("line {line}, column {column}: {message}")
            );
        }
        let err = parse_all("A { int x; }\nB { int x; int x; }").unwrap_err();
        assert_eq!((err.line(), err.column()), (2, 1));
        assert!(matches!(
            err.kind(),
            ParseErrorKind::Invalid(SchemaError::DuplicateField { .. })
        ));
    }

    #[test]
    fn key_lists_accept_what_java_accepts() {
        assert_eq!(
            Schema::parse("S Set<A> @HashKey();").unwrap().to_string(),
            "S Set<A>;"
        );
        assert_eq!(
            Schema::parse("S Set<A> @HashKey(a,);").unwrap().to_string(),
            "S Set<A> @HashKey(a);"
        );
        assert_eq!(
            Schema::parse("O @PrimaryKey( a , b.c ) { }")
                .unwrap()
                .to_string(),
            "O @PrimaryKey(a, b.c) {\n}"
        );
        assert!(Schema::parse("S Set<A> @HashKey(,a);").is_err());
    }

    #[test]
    fn generated_schemas_round_trip_through_text() {
        let mut rng = Rng::new(1);
        for _ in 0..2000 {
            let schema = generator::schema(&mut rng);
            let text = schema.to_string();
            assert_eq!(Schema::parse(&text).as_ref(), Ok(&schema), "{text}");
        }
        let model = generator::data_model(&mut rng, 30);
        let text: String = model.iter().map(|s| format!("{s}\n")).collect();
        assert_eq!(parse_all(&text).unwrap(), model);
    }

    /// Damaged text gives an error or a schema, never a panic.
    #[test]
    fn damaged_text_never_panics() {
        let mut rng = Rng::new(2);
        let alphabet: Vec<char> = "{}<>(),;@/*.-_ \n\"'aZ9é\u{a0}\0".chars().collect();
        for _ in 0..3000 {
            let mut chars: Vec<char> = generator::schema(&mut rng).to_string().chars().collect();
            for _ in 0..1 + rng.index(4) {
                let at = rng.index(chars.len() + 1);
                match rng.below(3) {
                    0 if at < chars.len() => {
                        chars.remove(at);
                    }
                    1 if at < chars.len() => chars[at] = *rng.pick(&alphabet),
                    _ => chars.insert(at, *rng.pick(&alphabet)),
                }
            }
            let text: String = chars.into_iter().collect();
            if let Ok(schema) = Schema::parse(&text) {
                // Whatever parses prints as text that parses to the same.
                assert_eq!(
                    Schema::parse(&schema.to_string()).as_ref(),
                    Ok(&schema),
                    "{text:?}"
                );
            }
            let _ = parse_all(&text);
        }
    }
}
