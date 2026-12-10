// SPDX-License-Identifier: Apache-2.0

package schema

import (
	"fmt"
	"unicode"
)

// Parse parses one schema in Hollow's schema language, the format
// [Schema.String] produces and Java's HollowSchemaParser parses. The text
// must hold exactly one schema; Parse returns an error for a syntax error,
// for text after the schema, and for a schema [Schema.Validate] refuses.
//
// As in Java, only the exact lower-case keywords int, long, float, double,
// boolean, string and bytes declare primitive fields; any other field type
// (including "String") is a reference to the type of that name.
func Parse(text string) (Schema, error) {
	p := newTextParser(text)
	s, err := p.parseSchema()
	if err != nil {
		return Schema{}, err
	}
	if tok := p.next(); tok.kind != tokenEOF {
		return Schema{}, fmt.Errorf("unexpected token %q after schema", tok.value)
	}
	return s, nil
}

// ParseAll parses every schema in a schema-language document, in
// declaration order. It returns an error, and no schemas, if any schema fails
// to parse as [Parse] would parse it. It does not check that the types the
// schemas refer to are declared.
// Like HollowSchemaParser.parseCollectionOfSchemas, tokens between schema
// declarations that cannot start one (such as a stray ';' after an object's
// closing brace) are skipped.
func ParseAll(text string) ([]Schema, error) {
	p := newTextParser(text)
	var schemas []Schema
	for {
		tok := p.peek()
		for tok.kind == tokenSymbol {
			p.next()
			tok = p.peek()
		}
		if tok.kind == tokenEOF {
			return schemas, nil
		}
		s, err := p.parseSchema()
		if err != nil {
			return nil, err
		}
		schemas = append(schemas, s)
	}
}

type textParser struct {
	lexer  *schemaLexer
	peeked *schemaToken
}

func newTextParser(text string) *textParser {
	return &textParser{lexer: &schemaLexer{input: []rune(text)}}
}

func (p *textParser) parseSchema() (Schema, error) {
	name, err := p.expectWord("schema name")
	if err != nil {
		return Schema{}, err
	}
	tok := p.next()
	if tok.kind == tokenWord {
		switch tok.value {
		case "List":
			return p.parseList(name)
		case "Set":
			return p.parseSet(name)
		case "Map":
			return p.parseMap(name)
		default:
			return Schema{}, fmt.Errorf("invalid schema kind %q after %s", tok.value, name)
		}
	}
	p.unread(tok)
	return p.parseObject(name)
}

func (p *textParser) parseObject(name string) (Schema, error) {
	primaryKey, err := p.parseKeyAnnotation("PrimaryKey")
	if err != nil {
		return Schema{}, err
	}
	if err := p.expectSymbol('{'); err != nil {
		return Schema{}, err
	}
	var fields []Field
	for p.peek().value != "}" {
		typeName, err := p.expectWord("field type")
		if err != nil {
			return Schema{}, err
		}
		fieldName, err := p.expectWord("field name")
		if err != nil {
			return Schema{}, err
		}
		if err := p.expectSymbol(';'); err != nil {
			return Schema{}, err
		}
		field := Field{Name: fieldName, Type: textFieldType(typeName)}
		if field.Type == Reference {
			field.ReferencedType = typeName
		}
		fields = append(fields, field)
	}
	if err := p.expectSymbol('}'); err != nil {
		return Schema{}, err
	}
	return Object(name, fields, primaryKey...)
}

func (p *textParser) parseList(name string) (Schema, error) {
	if err := p.expectSymbol('<'); err != nil {
		return Schema{}, err
	}
	element, err := p.expectWord("list element type")
	if err != nil {
		return Schema{}, err
	}
	if err := p.expectSymbol('>'); err != nil {
		return Schema{}, err
	}
	if err := p.expectSymbol(';'); err != nil {
		return Schema{}, err
	}
	return List(name, element)
}

func (p *textParser) parseSet(name string) (Schema, error) {
	if err := p.expectSymbol('<'); err != nil {
		return Schema{}, err
	}
	element, err := p.expectWord("set element type")
	if err != nil {
		return Schema{}, err
	}
	if err := p.expectSymbol('>'); err != nil {
		return Schema{}, err
	}
	hashKey, err := p.parseKeyAnnotation("HashKey")
	if err != nil {
		return Schema{}, err
	}
	if err := p.expectSymbol(';'); err != nil {
		return Schema{}, err
	}
	return Set(name, element, hashKey...)
}

func (p *textParser) parseMap(name string) (Schema, error) {
	if err := p.expectSymbol('<'); err != nil {
		return Schema{}, err
	}
	key, err := p.expectWord("map key type")
	if err != nil {
		return Schema{}, err
	}
	if err := p.expectSymbol(','); err != nil {
		return Schema{}, err
	}
	value, err := p.expectWord("map value type")
	if err != nil {
		return Schema{}, err
	}
	if err := p.expectSymbol('>'); err != nil {
		return Schema{}, err
	}
	hashKey, err := p.parseKeyAnnotation("HashKey")
	if err != nil {
		return Schema{}, err
	}
	if err := p.expectSymbol(';'); err != nil {
		return Schema{}, err
	}
	return Map(name, key, value, hashKey...)
}

func (p *textParser) parseKeyAnnotation(name string) ([]string, error) {
	if p.peek().value != "@" {
		return nil, nil
	}
	p.next()
	got, err := p.expectWord("annotation name")
	if err != nil {
		return nil, err
	}
	if got != name {
		return nil, fmt.Errorf("invalid annotation @%s, want @%s", got, name)
	}
	if err := p.expectSymbol('('); err != nil {
		return nil, err
	}
	var values []string
	for p.peek().value != ")" {
		value, err := p.expectWord("annotation field path")
		if err != nil {
			return nil, err
		}
		values = append(values, value)
		if p.peek().value == "," {
			p.next()
		}
	}
	if err := p.expectSymbol(')'); err != nil {
		return nil, err
	}
	return values, nil
}

func (p *textParser) expectWord(context string) (string, error) {
	tok := p.next()
	if tok.kind != tokenWord {
		return "", fmt.Errorf("expected %s, got %q", context, tok.value)
	}
	return tok.value, nil
}

func (p *textParser) expectSymbol(symbol rune) error {
	tok := p.next()
	if tok.value != string(symbol) {
		return fmt.Errorf("expected %q, got %q", string(symbol), tok.value)
	}
	return nil
}

func (p *textParser) peek() schemaToken {
	tok := p.next()
	p.unread(tok)
	return tok
}

func (p *textParser) next() schemaToken {
	if p.peeked != nil {
		tok := *p.peeked
		p.peeked = nil
		return tok
	}
	return p.lexer.next()
}

func (p *textParser) unread(tok schemaToken) {
	p.peeked = &tok
}

// textFieldType maps a DSL field type to a FieldType. The match is
// case-sensitive, as in HollowSchemaParser: "String" names a referenced type.
func textFieldType(value string) FieldType {
	switch value {
	case "int":
		return Int
	case "long":
		return Long
	case "float":
		return Float
	case "double":
		return Double
	case "boolean":
		return Boolean
	case "string":
		return String
	case "bytes":
		return Bytes
	default:
		return Reference
	}
}

type tokenKind int

const (
	tokenEOF tokenKind = iota
	tokenWord
	tokenSymbol
)

type schemaToken struct {
	kind  tokenKind
	value string
}

type schemaLexer struct {
	input []rune
	pos   int
}

func (l *schemaLexer) next() schemaToken {
	l.skipIgnored()
	if l.pos >= len(l.input) {
		return schemaToken{kind: tokenEOF}
	}
	ch := l.input[l.pos]
	if isWordRune(ch) {
		start := l.pos
		for l.pos < len(l.input) && (isWordRune(l.input[l.pos]) || l.input[l.pos] == '-') {
			l.pos++
		}
		return schemaToken{kind: tokenWord, value: string(l.input[start:l.pos])}
	}
	l.pos++
	return schemaToken{kind: tokenSymbol, value: string(ch)}
}

func (l *schemaLexer) skipIgnored() {
	for l.pos < len(l.input) {
		ch := l.input[l.pos]
		if unicode.IsSpace(ch) {
			l.pos++
			continue
		}
		if ch == '/' && l.pos+1 < len(l.input) && l.input[l.pos+1] == '/' {
			l.pos += 2
			for l.pos < len(l.input) && l.input[l.pos] != '\n' {
				l.pos++
			}
			continue
		}
		if ch == '/' && l.pos+1 < len(l.input) && l.input[l.pos+1] == '*' {
			l.pos += 2
			for l.pos+1 < len(l.input) && !(l.input[l.pos] == '*' && l.input[l.pos+1] == '/') {
				l.pos++
			}
			if l.pos+1 < len(l.input) {
				l.pos += 2
			}
			continue
		}
		return
	}
}

func isWordRune(ch rune) bool {
	return unicode.IsLetter(ch) || unicode.IsDigit(ch) || ch == '_' || ch == '.'
}
