// SPDX-License-Identifier: Apache-2.0

package main

import (
	"encoding/json"
	"fmt"
	"os"

	hollowdiff "github.com/shadow-technologies/hollow-native/go/diff"
	"github.com/shadow-technologies/hollow-native/go/read"
)

func main() {
	if len(os.Args) != 3 {
		fmt.Fprintln(os.Stderr, "usage: hollow-diff <before-snapshot> <after-snapshot>")
		os.Exit(2)
	}
	before, err := readSnapshot(os.Args[1])
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	after, err := readSnapshot(os.Args[2])
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	result := hollowdiff.Objects(before, after)
	out, err := json.MarshalIndent(result, "", "  ")
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	fmt.Println(string(out))
}

func readSnapshot(path string) (read.Engine, error) {
	f, err := os.Open(path)
	if err != nil {
		return read.Engine{}, err
	}
	defer f.Close()
	return read.ReadSnapshot(f)
}
