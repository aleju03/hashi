// the changelog's entry for a version as the release's text: the release page shows it, and
// through latest.json the update notice in the app does (helper/src/update.rs reads this shape)
const version = process.argv[2];
const entry = require("../counter/changelog.json").find((n) => n.version === version);
if (!entry) {
  console.error(`counter/changelog.json has nothing for ${version}`);
  process.exit(1);
}
const kinds = [["new", "New"], ["fixed", "Fixed"], ["changed", "Changed"]];
const parts = kinds
  .map(([kind, label]) => [label, entry.changes.filter((c) => c.kind === kind)])
  .filter(([, lines]) => lines.length > 0)
  .map(([label, lines]) => `### ${label}\n${lines.map((c) => `- ${c.text}`).join("\n")}`);
console.log(parts.join("\n\n"));
