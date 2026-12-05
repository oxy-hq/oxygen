import bash from "react-syntax-highlighter/dist/esm/languages/prism/bash";
import css from "react-syntax-highlighter/dist/esm/languages/prism/css";
import javascript from "react-syntax-highlighter/dist/esm/languages/prism/javascript";
import json from "react-syntax-highlighter/dist/esm/languages/prism/json";
import jsx from "react-syntax-highlighter/dist/esm/languages/prism/jsx";
import markdown from "react-syntax-highlighter/dist/esm/languages/prism/markdown";
import markup from "react-syntax-highlighter/dist/esm/languages/prism/markup";
import python from "react-syntax-highlighter/dist/esm/languages/prism/python";
import sql from "react-syntax-highlighter/dist/esm/languages/prism/sql";
import toml from "react-syntax-highlighter/dist/esm/languages/prism/toml";
import tsx from "react-syntax-highlighter/dist/esm/languages/prism/tsx";
import typescript from "react-syntax-highlighter/dist/esm/languages/prism/typescript";
import yaml from "react-syntax-highlighter/dist/esm/languages/prism/yaml";
import SyntaxHighlighter from "react-syntax-highlighter/dist/esm/prism-light";

// The full `Prism` build registers every refractor grammar (~1 MB). The product
// highlights the languages in `./language.ts` (`markup` is html/xml); these are
// the grammars for them, and their aliases (yml, ts, sh, ...) come with each.
// Any other language name falls back to plain text inside the highlighter, so an
// unregistered fence renders unhighlighted instead of throwing.
for (const grammar of [
  bash,
  css,
  javascript,
  json,
  jsx,
  markdown,
  markup,
  python,
  sql,
  toml,
  tsx,
  typescript,
  yaml
]) {
  SyntaxHighlighter.registerLanguage("", grammar);
}

export default SyntaxHighlighter;
