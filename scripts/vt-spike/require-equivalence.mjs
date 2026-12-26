// The web-only suite can skip native comparisons. The explicit gate cannot.
export default class RequireEquivalence {
  onTestRunEnd(modules, _errors, reason) {
    if (reason !== "passed") return;
    const tests = modules.flatMap((file) => [...file.children.allTests()]);
    const skipped = tests.filter((test) => test.result().state !== "passed");
    if (skipped.length) {
      throw new Error(
        `${skipped.length} VT cases did not run: ${skipped[0].fullName}`,
      );
    }
    const completed = tests.map((test) => test.meta().nativeVT).filter(Boolean);
    if (!completed.length) throw new Error("No native VT comparisons ran");
    const { total } = completed[0];
    for (const artifact of ["ghostty-vt.wasm", "ghostty-vt-scalar.wasm"]) {
      const cases = completed.filter((entry) => entry.artifact === artifact);
      const names = new Set(cases.map((entry) => entry.name));
      if (names.size !== total || cases.length !== total) {
        throw new Error(
          `Expected ${total} distinct native VT comparisons for ${artifact}, got ${cases.length} (${names.size} distinct)`,
        );
      }
      console.log(`Native VT and ${artifact}: ${names.size} comparisons passed`);
    }
  }
}
