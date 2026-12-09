package main

import (
	"flag"
	"fmt"
	"os"

	"github.com/shadow-technologies/hollow-native/go/codegen"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func main() {
	fs := flag.NewFlagSet(os.Args[0], flag.ExitOnError)
	apiName := fs.String("api-name", "", "generated dataset facade type name (default: HollowAPI)")
	getterPrefix := fs.String("getter-prefix", "", "prefix for generated accessor methods (example: Get)")
	booleanIsPrefix := fs.Bool("boolean-is-prefix", false, "generate Is<Field>() accessors for boolean fields when no getter prefix is set")
	goSourcePath := fs.String("go-source", "", "infer Hollow schemas from a Go source file with struct definitions")
	goTypeNames := fs.String("go-type", "", "comma-separated Go struct type names to infer (default: all structs in --go-source file)")
	if err := fs.Parse(os.Args[1:]); err != nil {
		os.Exit(2)
	}
	args := fs.Args()
	var (
		pkgName string
		schemas []schema.Schema
		err     error
	)
	if *goSourcePath != "" {
		if len(args) != 1 {
			fmt.Fprintln(os.Stderr, "usage: hollow-codegen [flags] --go-source=<go-file> [--go-type=<type1,type2>] <package>")
			os.Exit(2)
		}
		pkgName = args[0]
		schemas, err = schemasFromGoSource(*goSourcePath, *goTypeNames)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
	} else {
		if len(args) != 2 {
			fmt.Fprintln(os.Stderr, "usage: hollow-codegen [flags] <package> <schema-file>")
			os.Exit(2)
		}
		pkgName = args[0]
		schemaPath := args[1]
		data, err := os.ReadFile(schemaPath)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		schemas, err = schema.ParseAll(string(data))
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
	}
	out, err := codegen.GenerateAccessorsWithOptions(pkgName, schemas, codegen.GenerateOptions{
		APIName:         *apiName,
		GetterPrefix:    *getterPrefix,
		BooleanIsPrefix: *booleanIsPrefix,
	})
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	fmt.Print(string(out))
}
