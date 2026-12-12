import { registerHooks } from "node:module";

// The shipped TS sources use extensionless imports, resolved by Vite in-app.
registerHooks({
  resolve(specifier, context, nextResolve) {
    if (
      context.parentURL?.includes("/packages/ghostty-core/lib/") &&
      specifier.startsWith(".") &&
      !/\.[a-z]+$/u.test(specifier)
    ) {
      return nextResolve(`${specifier}.ts`, context);
    }
    return nextResolve(specifier, context);
  },
});
