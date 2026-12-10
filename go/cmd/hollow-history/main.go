// SPDX-License-Identifier: Apache-2.0

package main

import (
	"encoding/json"
	"fmt"
	"os"

	"github.com/shadow-technologies/hollow-native/go/history"
	"github.com/shadow-technologies/hollow-native/go/read"
)

func main() {
	if len(os.Args) != 4 {
		fmt.Fprintln(os.Stderr, "usage: hollow-history <type> <before-snapshot> <after-snapshot>")
		os.Exit(2)
	}
	typeName := os.Args[1]
	before, err := readSnapshot(os.Args[2])
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	after, err := readSnapshot(os.Args[3])
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	result, err := history.DiffObjects(before, after, typeName)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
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
