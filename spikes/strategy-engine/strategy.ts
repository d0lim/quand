// Written against TypeScript-only features (interfaces, parameter properties)
// so that transpilation is exercised, not just type stripping.
interface Indicator {
  next(x: number): number;
}

class Sma implements Indicator {
  private readonly buf: Float64Array;
  private i = 0;
  private n = 0;
  private sum = 0;
  constructor(private readonly len: number) {
    this.buf = new Float64Array(len);
  }
  next(x: number): number {
    this.sum += x - this.buf[this.i];
    this.buf[this.i] = x;
    this.i = this.i + 1 === this.len ? 0 : this.i + 1;
    if (this.n < this.len) this.n++;
    return this.n === this.len ? this.sum / this.len : NaN;
  }
}

let fast: Indicator;
let slow: Indicator;
let closes: Float64Array;

const step = (close: number): number => {
  const f = fast.next(close);
  const s = slow.next(close);
  return f > s ? 1 : 0;
};

const host = globalThis as any;
host.init = (f: number, s: number): void => {
  fast = new Sma(f);
  slow = new Sma(s);
};
host.bind = (c: Float64Array): void => {
  closes = c;
};
// 1) host passes the bar by value on every call
host.onBar = (_o: number, _h: number, _l: number, c: number, _v: number): number => step(c);
// 2) host passes only an index; prices live in shared memory
host.onIndex = (i: number): number => step(closes[i]);
// 3) one host call, loop stays inside the engine
host.run = (out: Float64Array): void => {
  for (let i = 0; i < closes.length; i++) out[i] = step(closes[i]);
};
