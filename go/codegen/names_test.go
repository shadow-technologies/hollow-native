// SPDX-License-Identifier: Apache-2.0

package codegen

import "testing"

func TestExportNameInitialisms(t *testing.T) {
	for in, want := range map[string]string{
		"id": "ID", "actorId": "ActorID", "movie_title": "MovieTitle", "movieTitle": "MovieTitle",
		"homepageUrl": "HomepageURL", "ids": "Ids", "identity": "Identity", "utf8Name": "UTF8Name",
		"HTTPServer": "HTTPServer", "9lives": "X9lives", "_": "Record", "Movie": "Movie",
	} {
		if got := exportName(in); got != want {
			t.Errorf("exportName(%q) = %q, want %q", in, got, want)
		}
	}
	for in, want := range map[string]string{"id": "id", "actorId": "actorID", "urlPath": "urlPath", "type": "type_", "a.b": "aB"} {
		if got := paramName(in); got != want {
			t.Errorf("paramName(%q) = %q, want %q", in, got, want)
		}
	}
	for in, want := range map[string]string{"Actor": "an", "Movie": "a", "Award": "an", "ListOfActor": "a"} {
		if got := article(in); got != want {
			t.Errorf("article(%q) = %q, want %q", in, got, want)
		}
	}
}
