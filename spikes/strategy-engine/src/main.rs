mod ts;
use std::time::{Duration, Instant};

pub struct Bars { o: Vec<f64>, h: Vec<f64>, l: Vec<f64>, c: Vec<f64>, v: Vec<f64> }

fn bars(n: usize) -> Bars {
    let mut s = 0x9E3779B97F4A7C15u64;
    let mut r = || { s ^= s << 13; s ^= s >> 7; s ^= s << 17; (s >> 11) as f64 / (1u64 << 53) as f64 };
    let mut b = Bars { o: vec![], h: vec![], l: vec![], c: vec![], v: vec![] };
    let mut p = 100.0;
    for _ in 0..n {
        let o = p;
        p *= 1.0 + (r() - 0.5) * 0.004;
        b.o.push(o); b.h.push(o.max(p)); b.l.push(o.min(p)); b.c.push(p); b.v.push(r() * 1000.0);
    }
    b
}

/// Host-side accounting: the position chosen at bar i earns the return of bar i+1.
struct Sim { pos: f64, prev: f64, equity: f64 }
impl Sim {
    fn new() -> Self { Sim { pos: 0.0, prev: f64::NAN, equity: 1.0 } }
    #[inline] fn mark(&mut self, c: f64) { if self.pos != 0.0 { self.equity *= c / self.prev } self.prev = c }
}
fn drive(b: &Bars, mut target: impl FnMut(usize) -> f64) -> f64 {
    let mut s = Sim::new();
    for i in 0..b.c.len() { s.mark(b.c[i]); s.pos = target(i) }
    s.equity
}

const MODES: [&str; 3] = ["onBar", "onIndex", "run"];

struct Report { engine: &'static str, start: Duration, runs: Vec<(Duration, f64)> }

fn native(b: &Bars) -> Report {
    struct Sma { buf: Vec<f64>, i: usize, n: usize, sum: f64 }
    impl Sma {
        fn new(l: usize) -> Self { Sma { buf: vec![0.0; l], i: 0, n: 0, sum: 0.0 } }
        fn next(&mut self, x: f64) -> f64 {
            let len = self.buf.len();
            self.sum += x - self.buf[self.i];
            self.buf[self.i] = x;
            self.i = if self.i + 1 == len { 0 } else { self.i + 1 };
            if self.n < len { self.n += 1 }
            if self.n == len { self.sum / len as f64 } else { f64::NAN }
        }
    }
    let (mut f, mut s) = (Sma::new(10), Sma::new(30));
    // dyn, so the strategy cannot be inlined into the engine loop
    let mut strat: Box<dyn FnMut(f64) -> f64> = Box::new(move |c| { let (a, b) = (f.next(c), s.next(c)); if a > b { 1.0 } else { 0.0 } });
    let t = Instant::now();
    let e = drive(b, |i| strat(b.c[i]));
    Report { engine: "Rust native", start: Duration::ZERO, runs: vec![(t.elapsed(), e)] }
}

mod v8e {
    use super::*;
    pub fn init() {
        let p = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(p);
        v8::V8::initialize();
    }
    fn bytes(v: &[f64]) -> Vec<u8> { v.iter().flat_map(|x| x.to_ne_bytes()).collect() }
    pub fn go(js: &str, b: &Bars, modes: &[&str], fast: f64, slow: f64) -> Report {
        let t0 = Instant::now();
        let iso = &mut v8::Isolate::new(v8::CreateParams::default());
        v8::scope!(let hs, iso);
        let ctx = v8::Context::new(hs, Default::default());
        let scope = &mut v8::ContextScope::new(hs, ctx);
        let code = v8::String::new(scope, js).unwrap();
        v8::Script::compile(scope, code, None).unwrap().run(scope).unwrap();
        let start = t0.elapsed();
        let global = ctx.global(scope);
        macro_rules! f { ($n:expr) => {{
            let k = v8::String::new(scope, $n).unwrap();
            v8::Local::<v8::Function>::try_from(global.get(scope, k.into()).unwrap()).unwrap()
        }}}
        let n = b.c.len();
        let undef: v8::Local<v8::Value> = v8::undefined(scope).into();
        let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes(&b.c)).make_shared();
        let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
        let arr = v8::Float64Array::new(scope, ab, 0, n).unwrap();
        f!("bind").call(scope, undef, &[arr.into()]);
        let mut runs = vec![];
        for m in modes {
            let args = [v8::Number::new(scope, fast).into(), v8::Number::new(scope, slow).into()];
            f!("init").call(scope, undef, &args);
            let func = f!(*m);
            let t = Instant::now();
            let e = match *m {
                "onBar" => drive(b, |i| {
                    v8::scope!(let s, scope);
                    let a = [b.o[i], b.h[i], b.l[i], b.c[i], b.v[i]].map(|x| v8::Number::new(s, x).into());
                    func.call(s, undef, &a).unwrap().number_value(s).unwrap()
                }),
                "onIndex" => drive(b, |i| {
                    v8::scope!(let s, scope);
                    let a = [v8::Integer::new(s, i as i32).into()];
                    func.call(s, undef, &a).unwrap().number_value(s).unwrap()
                }),
                _ => {
                    let ob = v8::ArrayBuffer::new(scope, n * 8);
                    let out = v8::Float64Array::new(scope, ob, 0, n).unwrap();
                    func.call(scope, undef, &[out.into()]).unwrap();
                    let p = ob.data().unwrap().as_ptr() as *const f64;
                    let o = unsafe { std::slice::from_raw_parts(p, n) };
                    drive(b, |i| o[i])
                }
            };
            runs.push((t.elapsed(), e));
        }
        Report { engine: "V8", start, runs }
    }
    /// Hostile strategies: does the host survive?
    pub fn hostile(name: &str, js: &str) {
        {
            let mut iso = v8::Isolate::new(v8::CreateParams::default().heap_limits(0, 64 << 20));
            let h = iso.thread_safe_handle();
            // Runs on every near-limit event. Headroom is fixed relative to the INITIAL limit:
            // returning a multiple of `cur` would let the heap double without bound.
            unsafe extern "C" fn near(data: *mut std::ffi::c_void, _cur: usize, initial: usize) -> usize {
                unsafe { (*(data as *const v8::IsolateHandle)).terminate_execution() };
                initial + (16 << 20)
            }
            let hb = Box::new(h.clone());
            iso.add_near_heap_limit_callback(near, &*hb as *const _ as *mut _);
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            let w = std::thread::spawn(move || { if rx.recv_timeout(Duration::from_millis(500)).is_err() { h.terminate_execution(); } });
            let t = Instant::now();
            {
                v8::scope!(let hs, &mut iso);
                let ctx = v8::Context::new(hs, Default::default());
                let scope = &mut v8::ContextScope::new(hs, ctx);
                let c = v8::String::new(scope, js).unwrap();
                let r = v8::Script::compile(scope, c, None).unwrap().run(scope);
                println!("  V8 {name}: stopped={} after {:?}", r.is_none(), t.elapsed());
            }
            drop(tx); w.join().unwrap();
        }
    }
}

fn quickjs(js: &str, b: &Bars) -> Report {
    use rquickjs::{Context, Function, Runtime, TypedArray};
    let t0 = Instant::now();
    let rt = Runtime::new().unwrap();
    let ctx = Context::full(&rt).unwrap();
    ctx.with(|ctx| {
        ctx.eval::<(), _>(js).unwrap();
        let start = t0.elapsed();
        let g = ctx.globals();
        let n = b.c.len();
        let arr = TypedArray::<f64>::new_copy(ctx.clone(), &b.c).unwrap();
        g.get::<_, Function>("bind").unwrap().call::<_, ()>((arr,)).unwrap();
        let runs = MODES.iter().map(|m| {
            g.get::<_, Function>("init").unwrap().call::<_, ()>((10.0, 30.0)).unwrap();
            let f: Function = g.get(*m).unwrap();
            let t = Instant::now();
            let e = match *m {
                "onBar" => drive(b, |i| f.call((b.o[i], b.h[i], b.l[i], b.c[i], b.v[i])).unwrap()),
                "onIndex" => drive(b, |i| f.call((i as i32,)).unwrap()),
                _ => {
                    let out = TypedArray::<f64>::new(ctx.clone(), vec![0.0; n]).unwrap();
                    f.call::<_, ()>((out.clone(),)).unwrap();
                    let o = unsafe { out.as_slice() };
                    drive(b, |i| o[i])
                }
            };
            (t.elapsed(), e)
        }).collect();
        Report { engine: "QuickJS-ng", start, runs }
    })
}

fn quickjs_hostile(name: &str, js: &str) {
    use rquickjs::{Context, Runtime};
    {
        let rt = Runtime::new().unwrap();
        rt.set_memory_limit(64 << 20);
        let t = Instant::now();
        rt.set_interrupt_handler(Some(Box::new(move || t.elapsed() > Duration::from_millis(500))));
        let ctx = Context::full(&rt).unwrap();
        let r = ctx.with(|c| c.eval::<(), _>(js).is_err());
        println!("  QuickJS {name}: stopped={r} after {:?}", t.elapsed());
    }
}

fn boa(js: &str, b: &Bars) -> Report {
    use boa_engine::{Context, JsValue, Source, js_string, object::builtins::JsFloat64Array};
    let t0 = Instant::now();
    let mut cx = Context::default();
    cx.eval(Source::from_bytes(js)).unwrap();
    let start = t0.elapsed();
    let g = cx.global_object();
    let u = JsValue::undefined();
    let arr = JsFloat64Array::from_iter(b.c.iter().copied(), &mut cx).unwrap();
    let bind = g.get(js_string!("bind"), &mut cx).unwrap().as_callable().unwrap();
    bind.call(&u, &[arr.into()], &mut cx).unwrap();
    let mut runs = vec![];
    for m in MODES {
        let init = g.get(js_string!("init"), &mut cx).unwrap().as_callable().unwrap();
        init.call(&u, &[10.0.into(), 30.0.into()], &mut cx).unwrap();
        let f = g.get(js_string!(m), &mut cx).unwrap().as_callable().unwrap();
        let t = Instant::now();
        let e = match m {
            "onBar" => drive(b, |i| f.call(&u, &[b.o[i], b.h[i], b.l[i], b.c[i], b.v[i]].map(JsValue::from), &mut cx).unwrap().as_number().unwrap()),
            "onIndex" => drive(b, |i| f.call(&u, &[JsValue::from(i as i32)], &mut cx).unwrap().as_number().unwrap()),
            _ => {
                let out = JsFloat64Array::from_iter(std::iter::repeat_n(0.0, b.c.len()), &mut cx).unwrap();
                f.call(&u, &[out.clone().into()], &mut cx).unwrap();
                // element-wise read back is host cost, so stop the clock first
                let d = t.elapsed();
                let o: Vec<f64> = (0..b.c.len()).map(|i| out.get(i, &mut cx).unwrap().as_number().unwrap()).collect();
                let t2 = Instant::now();
                let e = drive(b, |i| o[i]);
                runs.push((d + t2.elapsed(), e));
                continue;
            }
        };
        runs.push((t.elapsed(), e));
    }
    Report { engine: "Boa", start, runs }
}

fn bench() {
    let src = std::fs::read_to_string("strategy.ts").unwrap();
    let t = Instant::now();
    let js = ts::to_js(&src).unwrap();
    println!("TS->JS: {:?}", t.elapsed());
    std::fs::create_dir_all("out").unwrap();
    std::fs::write("out/strategy.js", &js).unwrap();
    println!("syntax error is reported: {}", ts::to_js("const x: number = ;").is_err());

    let n = 1_000_000;
    let b = bars(n);
    std::fs::write("out/bars.f64", [&b.o, &b.h, &b.l, &b.c, &b.v].iter().flat_map(|v| v.iter().flat_map(|x| x.to_le_bytes())).collect::<Vec<u8>>()).unwrap();
    v8e::init();
    v8e::go(&js, &b, &MODES, 10., 30.); // process-level warmup
    let base = native(&b);
    let want = base.runs[0].1;
    println!("\nns/bar, {n} bars{:>22}{:>10}{:>10}{:>10}", "start", MODES[0], MODES[1], MODES[2]);
    for r in [base, v8e::go(&js, &b, &MODES, 10., 30.), quickjs(&js, &b), boa(&js, &b)] {
        print!("{:<18}{:>18.2?}", r.engine, r.start);
        for (d, e) in &r.runs {
            assert_eq!(e.to_bits(), want.to_bits(), "{} diverged", r.engine);
            print!("{:>10.1}", d.as_nanos() as f64 / n as f64);
        }
        println!();
    }
    println!("equity {want} (bit-identical across engines)");

}

fn sweep() {
    let js = ts::to_js(&std::fs::read_to_string("strategy.ts").unwrap()).unwrap();
    let n = 1_000_000;
    let b = bars(n);
    v8e::init();
    println!("\nparameter sweep: 40 V8 backtests x {n} bars, fresh isolate each, onIndex");
    for threads in [1usize, 4, 8] {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let jobs = 40;
        let t = Instant::now();
        std::thread::scope(|s| for _ in 0..threads { s.spawn(|| loop {
            let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if j >= jobs { break }
            v8e::go(&js, &b, &["onIndex"], 5. + (j % 20) as f64, 30. + (j / 20) as f64 * 5.);
        }); });
        let d = t.elapsed();
        println!("  {threads} threads: {d:.2?}, {:.0}M bars/s", (jobs * n) as f64 / d.as_secs_f64() / 1e6);
    }
}

const HOSTILE: [(&str, &str); 2] = [
    ("infinite loop", "for(;;){}"),
    ("memory bomb", "const a=[]; for(;;) a.push(new Array(1000).fill(1.5))"),
];
const RSS_CAP_MB: u64 = 256;

fn rss_mb(pid: u32) -> Option<u64> {
    let o = std::process::Command::new("/bin/ps").args(["-o", "rss=", "-p", &pid.to_string()]).output().ok()?;
    String::from_utf8(o.stdout).ok()?.trim().parse::<u64>().ok().map(|k| k / 1024)
}

/// Each hostile strategy runs in a child process; the parent enforces a hard RSS cap.
fn hostile() {
    println!("hostile strategies: 500ms deadline, 64MB heap, {RSS_CAP_MB}MB process cap");
    for engine in ["quickjs", "v8"] {
        for k in 0..HOSTILE.len() {
            let mut c = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["hostile-child", engine, &k.to_string()]).stderr(std::process::Stdio::null()).spawn().unwrap();
            let (t, mut peak, mut killed) = (Instant::now(), 0, false);
            let status = loop {
                if let Some(s) = c.try_wait().unwrap() { break s }
                peak = peak.max(rss_mb(c.id()).unwrap_or(0));
                if !killed && (peak > RSS_CAP_MB || t.elapsed() > Duration::from_secs(3)) { c.kill().unwrap(); killed = true }
                std::thread::sleep(Duration::from_millis(5));
            };
            println!("    [{engine} / {}] {status}, peak {peak}MB, killed by parent: {killed}", HOSTILE[k].0);
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("bench") => bench(),
        Some("sweep") => sweep(),
        Some("hostile") => hostile(),
        Some("hostile-child") => {
            let (name, js) = HOSTILE[a[3].parse::<usize>().unwrap()];
            if a[2] == "v8" { v8e::init(); v8e::hostile(name, js) } else { quickjs_hostile(name, js) }
        }
        _ => eprintln!("usage: strategy-engine-spike bench|sweep|hostile"),
    }
}
