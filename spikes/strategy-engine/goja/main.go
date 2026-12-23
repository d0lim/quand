// Same strategy, bars and accounting as ../src/main.rs, on goja.
package main

import (
	"encoding/binary"
	"fmt"
	"math"
	"os"
	"time"

	"github.com/dop251/goja"
)

func must[T any](v T, err error) T {
	if err != nil {
		panic(err)
	}
	return v
}

func main() {
	js := string(must(os.ReadFile("../out/strategy.js")))
	raw := must(os.ReadFile("../out/bars.f64"))
	n := len(raw) / 40
	col := make([][]float64, 5)
	for k := range col {
		col[k] = make([]float64, n)
		for i := range col[k] {
			col[k][i] = math.Float64frombits(binary.LittleEndian.Uint64(raw[(k*n+i)*8:]))
		}
	}
	c := col[3]
	drive := func(target func(int) float64) float64 {
		pos, prev, eq := 0.0, math.NaN(), 1.0
		for i := 0; i < n; i++ {
			if pos != 0 {
				eq *= c[i] / prev
			}
			prev = c[i]
			pos = target(i)
		}
		return eq
	}
	t0 := time.Now()
	vm := goja.New()
	must(vm.RunString(js))
	start := time.Since(t0)
	fn := func(name string) goja.Callable {
		f, ok := goja.AssertFunction(vm.Get(name))
		if !ok {
			panic(name)
		}
		return f
	}
	u := goja.Undefined()
	typed := func(b []byte) goja.Value {
		vm.Set("__b", vm.NewArrayBuffer(b))
		return must(vm.RunString("new Float64Array(__b)"))
	}
	must(fn("bind")(u, typed(raw[3*n*8:4*n*8])))
	fmt.Printf("%-18s%18v", "goja (Go)", start)
	for _, m := range []string{"onBar", "onIndex", "run"} {
		must(fn("init")(u, vm.ToValue(10), vm.ToValue(30)))
		f := fn(m)
		t := time.Now()
		var e float64
		switch m {
		case "onBar":
			e = drive(func(i int) float64 {
				return must(f(u, vm.ToValue(col[0][i]), vm.ToValue(col[1][i]), vm.ToValue(col[2][i]), vm.ToValue(c[i]), vm.ToValue(col[4][i]))).ToFloat()
			})
		case "onIndex":
			e = drive(func(i int) float64 { return must(f(u, vm.ToValue(i))).ToFloat() })
		case "run":
			out := make([]byte, n*8)
			must(f(u, typed(out)))
			e = drive(func(i int) float64 { return math.Float64frombits(binary.LittleEndian.Uint64(out[i*8:])) })
		}
		fmt.Printf("%10.1f", float64(time.Since(t).Nanoseconds())/float64(n))
		_ = e
		defer fmt.Printf("  equity[%s]=%v\n", m, e)
	}
	fmt.Println()
}
