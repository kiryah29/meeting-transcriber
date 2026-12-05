// Joins logic.js into page.html → dist/index.html (one self-contained page).
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
const here = new URL(".", import.meta.url);
const logic = readFileSync(new URL("logic.js", here), "utf8").replace(/^export /gm, "");
const page = readFileSync(new URL("page.html", here), "utf8");
if (!page.includes("/*LOGIC*/")) throw new Error("page.html has no /*LOGIC*/ marker");
mkdirSync(new URL("dist/", here), { recursive: true });
writeFileSync(new URL("dist/index.html", here), page.replace("/*LOGIC*/", () => logic));
console.log("wrote app/dist/index.html");
