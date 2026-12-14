// SPDX-License-Identifier: Apache-2.0

// Package godriver is the Go implementation of the parity driver protocol
// (parity/README.md). It maps each protocol command onto the public Go Hollow
// API the way an application would use it, so that the parity suite measures
// the library rather than the driver.
package godriver

import (
	"fmt"
	"strconv"
	"strings"
)

// Run executes one protocol command. A panic inside the library is reported
// as an error so that one crash fails a single check rather than the suite.
func Run(args []string) (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("panic: %v", r)
		}
	}()
	if len(args) == 0 {
		return fmt.Errorf("usage: <produce|produce-mapped|dump|query|bench|refresh> ...")
	}
	a, err := parseArgs(args[1:])
	if err != nil {
		return err
	}
	switch args[0] {
	case "produce":
		return produce(a)
	case "produce-mapped":
		return produceMapped(a)
	case "dump":
		return dump(a)
	case "query":
		return query(a)
	case "refresh":
		return refresh(a)
	case "bench":
		return bench(a)
	default:
		return fmt.Errorf("unknown command %s", args[0])
	}
}

// arguments holds `--flag value` pairs and positional arguments.
type arguments struct {
	flags      map[string]string
	positional []string
}

func parseArgs(args []string) (arguments, error) {
	a := arguments{flags: map[string]string{}}
	for i := 0; i < len(args); i++ {
		if name, ok := strings.CutPrefix(args[i], "--"); ok {
			if i+1 >= len(args) {
				return a, fmt.Errorf("missing value for --%s", name)
			}
			i++
			a.flags[name] = args[i]
		} else {
			a.positional = append(a.positional, args[i])
		}
	}
	return a, nil
}

func (a arguments) require(flag string) (string, error) {
	v, ok := a.flags[flag]
	if !ok {
		return "", fmt.Errorf("missing --%s", flag)
	}
	return v, nil
}

func (a arguments) int(flag string, dflt int64) (int64, error) {
	v, ok := a.flags[flag]
	if !ok {
		return dflt, nil
	}
	return strconv.ParseInt(v, 10, 64)
}
