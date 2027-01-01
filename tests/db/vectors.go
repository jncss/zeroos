// Makes goisam.db and vectors.txt, which the tests compare with. It uses packages that are only for
// goisam itself: copy it to cmd/vectors/main.go in its source (version 0.19), and there:
//
//	go run ./cmd/vectors <this directory>
package main

import (
	"encoding/hex"
	"fmt"
	"hash/crc32"
	"log"
	"math"
	"os"
	"path/filepath"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/jncss/goisam"
	"github.com/jncss/goisam/internal/keyenc"
	"github.com/jncss/goisam/internal/record"
)

type Client struct {
	ID    int64   `goisam:"id,key,serial"`
	Name  string  `goisam:"name,index:text"`
	City  *string `goisam:"city,index"`
	Notes string  `goisam:"notes"`
}
type Reading struct {
	Sensor string    `goisam:"sensor,key:1"`
	At     time.Time `goisam:"at,key:2:desc"`
	Value  float64   `goisam:"value"`
	Good   bool      `goisam:"good"`
	Raw    []byte    `goisam:"raw"`
	Client int64     `goisam:"client,index,ref=clients"`
}

func must(err error) {
	if err != nil {
		log.Fatal(err)
	}
}

func main() {
	dir := os.Args[1]
	path := filepath.Join(dir, "goisam.db")
	os.Remove(path)
	db, err := goisam.Open(path, &goisam.Options{PageSize: 1024})
	must(err)
	clients, err := goisam.OpenStore[Client](db, "clients")
	must(err)
	readings, err := goisam.OpenStore[Reading](db, "readings")
	must(err)
	vic := "Vic"
	must(clients.Insert(&Client{Name: "Àngels", City: &vic, Notes: strings.Repeat("long ", 1000)}, &Client{Name: "Biel"}))
	for i := range 60 {
		must(readings.Insert(&Reading{Sensor: []string{"kitchen", "garage"}[i%2], At: time.Unix(1_800_000_000+int64(i)*60, 0),
			Value: float64(i) - 20.5, Good: i%3 == 0, Raw: []byte{byte(i), 0, 255}, Client: int64(1 + i%2)}))
	}
	_, err = readings.Where(func(r *Reading) bool { return r.Value > 20 }).Delete()
	must(err)
	must(db.Close())

	out, err := os.Create(filepath.Join(dir, "vectors.txt"))
	must(err)
	defer out.Close()
	fmt.Fprintln(out, "# Made by goisam, with tests/db/vectors.go: see there.")
	// What each letter becomes.
	sum := crc32.New(crc32.MakeTable(crc32.Castagnoli))
	for r := rune(0); r < 0x11000; r++ {
		if utf8.ValidRune(r) {
			sum.Write([]byte(keyenc.Fold(string(r))))
			sum.Write([]byte{'\n'})
		}
	}
	fmt.Fprintf(out, "fold %08x\n", sum.Sum32())

	vals := []struct {
		text string
		kind keyenc.Kind
		v    any
	}{
		{"int:0", keyenc.Int64, int64(0)}, {"int:-1", keyenc.Int64, int64(-1)}, {"int:9223372036854775807", keyenc.Int64, int64(math.MaxInt64)}, {"int:-9223372036854775808", keyenc.Int64, int64(math.MinInt64)},
		{"unsigned:0", keyenc.Uint64, uint64(0)}, {"unsigned:18446744073709551615", keyenc.Uint64, uint64(math.MaxUint64)},
		{"float:0", keyenc.Float64, 0.0}, {"float:-0", keyenc.Float64, math.Copysign(0, -1)}, {"float:-1.5", keyenc.Float64, -1.5}, {"float:1e300", keyenc.Float64, 1e300}, {"float:inf", keyenc.Float64, math.Inf(1)}, {"float:-inf", keyenc.Float64, math.Inf(-1)}, {"float:NaN", keyenc.Float64, math.NaN()},
		{"text:", keyenc.String, ""}, {"text:Col·legi ÀÇ", keyenc.String, "Col·legi ÀÇ"},
		{"bytes:00ff0001", keyenc.Bytes, []byte{0, 255, 0, 1}}, {"bytes:", keyenc.Bytes, []byte{}},
		{"bool:true", keyenc.Bool, true}, {"bool:false", keyenc.Bool, false}, {"null", keyenc.Int64, nil},
	}
	for _, x := range vals {
		for flags := range 8 {
			f := keyenc.Field{Name: "x", Kind: x.kind, Desc: flags&1 != 0, Nullable: flags&2 != 0, Text: flags&4 != 0}
			if x.v == nil && !f.Nullable || f.Text && x.kind != keyenc.String {
				continue
			}
			k, err := keyenc.Spec{f}.Encode(nil, x.v)
			must(err)
			fmt.Fprintf(out, "key\t%s\t%d\t%d\t%s\n", x.text, x.kind, flags, hex.EncodeToString(k))
		}
	}
	// A record with a field of each kind, and the same one with half of them null.
	var types []record.Type
	all := []any{int64(-5), "àb", uint64(7), []byte{1, 0}, 2.25, true, "", int64(9), "end"}
	kinds := []keyenc.Kind{1, 4, 2, 5, 3, 6, 4, 1, 4}
	for i, k := range kinds {
		types = append(types, record.Type{Name: fmt.Sprint(i), Kind: k, Nullable: i%2 == 1})
	}
	l := record.NewLayout(258, types)
	for range 2 {
		b, err := l.Append(nil, all)
		must(err)
		fmt.Fprintf(out, "record\t%s\n", hex.EncodeToString(b))
		for i := 1; i < len(all); i += 2 {
			all[i] = nil
		}
	}
}
