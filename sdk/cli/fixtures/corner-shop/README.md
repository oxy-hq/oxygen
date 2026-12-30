# Corner shop

A made-up workspace with one small custom app, for the tests of the commands that open an app on this
machine: `oxyc demo`, `numbers`, `compare`, `first-user`, `model check`. Nothing here is anybody's data.

The app has no framework and nothing to install. `node build.mjs` copies its pages to `out/`, which is
all a build is to the commands under test.

- **Order plan** (the first page) asks the data model four questions and works out in the browser how
  many of each item to order. `page/rule.js` is that rule, on its own, so a test can check what a
  command found on the screen against the rule itself.
- **Notes** reads and writes the app's own table through two functions.
