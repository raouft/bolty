// The demo always opens on the same Tuesday morning, so it matches the screenshots around it.
const RealDate = Date;
const offset = new RealDate(2026, 2, 3, 10, 24).getTime() - RealDate.now();
class DemoDate extends RealDate {
  constructor(...args: any[]) {
    if (args.length) super(...(args as [number]));
    else super(RealDate.now() + offset);
  }
  static now() { return RealDate.now() + offset; }
}
globalThis.Date = DemoDate as DateConstructor;
