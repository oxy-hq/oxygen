import { cpSync, rmSync } from "node:fs";

rmSync("out", { recursive: true, force: true });
cpSync("page", "out", { recursive: true });
cpSync("public", "out", { recursive: true });
cpSync("oxy-app.json", "out/oxy-app.json");
