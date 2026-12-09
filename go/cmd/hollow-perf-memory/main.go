package main

import (
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"runtime"
	"runtime/debug"
	"strconv"
	"strings"
	"time"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

var sinkReadEngine read.Engine

type memoryResult struct {
	Runtime              string `json:"runtime"`
	GoVersion            string `json:"go_version"`
	Records              int    `json:"records"`
	SnapshotBytes        int    `json:"snapshot_bytes"`
	BaselineHeapBytes    uint64 `json:"baseline_heap_bytes"`
	LoadedHeapBytes      uint64 `json:"loaded_heap_bytes"`
	HeapDeltaBytes       int64  `json:"heap_delta_bytes"`
	BaselineRSSBytes     int64  `json:"baseline_rss_bytes"`
	LoadedRSSBytes       int64  `json:"loaded_rss_bytes"`
	RSSDeltaBytes        int64  `json:"rss_delta_bytes"`
	MeasurementTimestamp string `json:"measurement_timestamp_utc"`
}

func main() {
	records := flag.Int("records", 1_000_000, "number of records to load")
	flag.Parse()
	if *records <= 0 {
		failf("records must be > 0")
	}
	writeEngine, err := buildRoundTripState(*records)
	if err != nil {
		failf("build state: %v", err)
	}
	snapshot, err := writeSnapshot(writeEngine)
	if err != nil {
		failf("write snapshot: %v", err)
	}
	writeEngine = nil
	forceGC()
	baselineHeap := heapBytes()
	baselineRSS := rssBytes()
	loaded, err := read.ReadSnapshot(bytes.NewReader(snapshot))
	if err != nil {
		failf("load snapshot: %v", err)
	}
	sinkReadEngine = loaded
	forceGC()
	loadedHeap := heapBytes()
	loadedRSS := rssBytes()
	result := memoryResult{
		Runtime:              "go",
		GoVersion:            runtime.Version(),
		Records:              *records,
		SnapshotBytes:        len(snapshot),
		BaselineHeapBytes:    baselineHeap,
		LoadedHeapBytes:      loadedHeap,
		HeapDeltaBytes:       int64(loadedHeap) - int64(baselineHeap),
		BaselineRSSBytes:     baselineRSS,
		LoadedRSSBytes:       loadedRSS,
		RSSDeltaBytes:        deltaRSS(baselineRSS, loadedRSS),
		MeasurementTimestamp: time.Now().UTC().Format(time.RFC3339),
	}
	encoder := json.NewEncoder(os.Stdout)
	encoder.SetIndent("", "  ")
	if err := encoder.Encode(result); err != nil {
		failf("encode result: %v", err)
	}
}

func buildRoundTripState(records int) (*write.Engine, error) {
	engine := write.New()
	objectSchema, err := schema.Object("TestObject", []schema.Field{
		{Name: "f1", Type: schema.Int},
		{Name: "f2", Type: schema.String},
	})
	if err != nil {
		return nil, err
	}
	if err := engine.AddType(objectSchema); err != nil {
		return nil, err
	}
	for idx := 0; idx < records; idx++ {
		if _, err := engine.Add("TestObject", write.Record{
			"f1": int32(1),
			"f2": strconv.Itoa(idx),
		}); err != nil {
			return nil, err
		}
	}
	return engine, nil
}

func writeSnapshot(engine *write.Engine) ([]byte, error) {
	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		return nil, err
	}
	return snapshot.Bytes(), nil
}

func forceGC() {
	for i := 0; i < 3; i++ {
		runtime.GC()
		debug.FreeOSMemory()
	}
}

func heapBytes() uint64 {
	var stats runtime.MemStats
	runtime.ReadMemStats(&stats)
	return stats.HeapAlloc
}

func rssBytes() int64 {
	data, err := os.ReadFile("/proc/self/statm")
	if err != nil {
		return -1
	}
	fields := strings.Fields(string(data))
	if len(fields) < 2 {
		return -1
	}
	residentPages, err := strconv.ParseInt(fields[1], 10, 64)
	if err != nil {
		return -1
	}
	return residentPages * int64(os.Getpagesize())
}

func deltaRSS(before, after int64) int64 {
	if before < 0 || after < 0 {
		return -1
	}
	return after - before
}

func failf(format string, args ...any) {
	_, _ = fmt.Fprintf(os.Stderr, format+"\n", args...)
	os.Exit(1)
}
