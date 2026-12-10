// SPDX-License-Identifier: Apache-2.0

package schema

import (
	"bytes"
	"testing"
)

func FuzzSchemaTextBinaryRoundTrip(f *testing.F) {
	f.Add("Movie @PrimaryKey(id) {\n\tlong id;\n\tstring title;\n}")
	f.Add("MovieList List<Movie>;")
	f.Add("MovieSet Set<Movie> @HashKey(id);")
	f.Add("MovieMap Map<String,Movie> @HashKey(id);")
	f.Fuzz(func(t *testing.T, text string) {
		s, err := Parse(text)
		if err != nil {
			t.Skip()
		}
		var buf bytes.Buffer
		if err := WriteBinary(&buf, s); err != nil {
			t.Fatalf("WriteBinary() error = %v", err)
		}
		got, err := ReadBinary(bytes.NewReader(buf.Bytes()))
		if err != nil {
			t.Fatalf("ReadBinary() error = %v", err)
		}
		if got.String() != s.String() {
			t.Fatalf("round trip = %q, want %q", got.String(), s.String())
		}
	})
}
