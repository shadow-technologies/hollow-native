// SPDX-License-Identifier: Apache-2.0

package main

import (
	"fmt"
	"os"

	"github.com/shadow-technologies/hollow-native/go/parity/godriver"
)

func main() {
	if err := godriver.Run(os.Args[1:]); err != nil {
		fmt.Fprintln(os.Stderr, "hollow-parity:", err)
		os.Exit(1)
	}
}
