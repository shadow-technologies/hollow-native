// SPDX-License-Identifier: Apache-2.0

package stringifier_test

import (
	"bytes"
	"encoding/json"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/stringifier"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Actor struct {
	Name string `hollow:"name"`
}

type Movie struct {
	ID    int64    `hollow:"id,key"`
	Title string   `hollow:"title,inline"`
	Year  *int32   `hollow:"year,inline"`
	Cast  []Actor  `hollow:"cast"`
	Tags  []string `hollow:"tags,set"`
}

func movieState() read.Engine {
	engine := write.New()
	m := Movie{ID: 1, Title: "The Matrix", Cast: []Actor{{"Keanu Reeves"}}, Tags: []string{"sci-fi", "action"}}
	if _, err := write.AddStruct(engine, m); err != nil {
		panic(err)
	}
	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		panic(err)
	}
	state, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		panic(err)
	}
	return state
}

// Object renders a record and the records it references on one line.
func ExampleObject() {
	text, err := stringifier.Object(movieState(), "Movie", 0)
	if err != nil {
		panic(err)
	}
	fmt.Println(text)
	// Output:
	// Movie(0){id:1, title:"The Matrix", year:null, cast:[Actor(0){name:String(0){value:"Keanu Reeves"}}], tags:{String(1){value:"sci-fi"}, String(2){value:"action"}}}
}

// ObjectJSON renders the same record as JSON, indented here for reading.
func ExampleObjectJSON() {
	text, err := stringifier.ObjectJSON(movieState(), "Movie", 0)
	if err != nil {
		panic(err)
	}
	var out bytes.Buffer
	if err := json.Indent(&out, []byte(text), "", "  "); err != nil {
		panic(err)
	}
	fmt.Println(out.String())
	// Output:
	// {
	//   "_ordinal": 0,
	//   "_type": "Movie",
	//   "cast": [
	//     {
	//       "_ordinal": 0,
	//       "_type": "Actor",
	//       "name": {
	//         "_ordinal": 0,
	//         "_type": "String",
	//         "value": "Keanu Reeves"
	//       }
	//     }
	//   ],
	//   "id": 1,
	//   "tags": [
	//     {
	//       "_ordinal": 1,
	//       "_type": "String",
	//       "value": "sci-fi"
	//     },
	//     {
	//       "_ordinal": 2,
	//       "_type": "String",
	//       "value": "action"
	//     }
	//   ],
	//   "title": "The Matrix",
	//   "year": null
	// }
}
