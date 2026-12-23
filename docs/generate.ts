// Writes docs/content/configuration.mdx from the JSON schemas of a tape and of an edit file: a table of every step,
// and a section for every object and value type the steps and files use, each linked from where it appears. The docs
// site runs it before copying docs/content.
import { execFileSync } from "node:child_process"
import { readFileSync, writeFileSync } from "node:fs"

type Schema = {
  $ref?: string
  allOf?: Schema[]
  anyOf?: Schema[]
  const?: unknown
  description?: string
  enum?: unknown[]
  examples?: unknown[]
  items?: Schema
  maximum?: number
  minimum?: number
  not?: Schema
  oneOf?: Schema[]
  pattern?: string
  properties?: Record<string, Schema>
  required?: string[]
  title?: string
  type?: string | string[]
  $defs?: Record<string, Schema>
}

const tapeFile = "schema/taperec.schema.json"
const editFile = "schema/taperec-edit.schema.json"
const example = "examples/hello.yaml"
const out = "docs/content/configuration.mdx"

const git = (...args: string[]) => execFileSync("git", args, { encoding: "utf8" }).trim()

// Date the page from the full history, so it takes the commit that last changed its own inputs
if (git("rev-parse", "--is-shallow-repository") === "true") {
  throw new Error("docs/generate.ts needs the full git history to date its page, as from git clone without --depth")
}

// The page last changes with the newest commit of the files it is written from, the generator included
const inputs = [tapeFile, editFile, example, import.meta.filename]
const lastmod = git("log", "-1", "--format=%cI", "--", ...inputs)
// Take the date of a committed input, and stop on files git has yet to record
if (lastmod === "") {
  throw new Error(`docs/generate.ts needs a commit of ${inputs.join(", ")} to date its page`)
}

const read = (file: string): Schema => JSON.parse(readFileSync(file, "utf8"))
const tape = read(tapeFile)
const edit = read(editFile)
const defs: Record<string, Schema> = { ...edit.$defs, ...tape.$defs }

// Plain text and the version read in place, and steps link to their table, while every other definition has a section
const inline: Record<string, string> = { Name: "text", Step: "[step](#steps)", Text: "text", Version: "`1`" }
const anchor = (name: string) => name.toLowerCase()
const link = (name: string) => inline[name] ?? `[${name}](#${anchor(name)})`

// prose joins the schema's wrapped lines, links its references to definitions and keeps table cells whole: MDX reads
// braces and angle brackets outside code, and tables split on pipes everywhere
const prose = (s = "") =>
  s
    .replace(/\s*\n\s*/g, " ")
    .replace(/\[`(\w+)`\](?!\()/g, (_, name: string) => `[\`${name}\`](#${anchor(name)})`)
    .split(/(`[^`]*`)/)
    .map((part) => (part.startsWith("`") ? part : part.replace(/[{}]/g, "\\$&").replace(/</g, "&lt;")))
    .join("")
    .replace(/\|/g, "\\|")
const code = (s: unknown) => `\`${String(s).replace(/\|/g, "\\|")}\``
const table = (head: string[], rows: string[][]) =>
  [`| ${head.join(" | ")} |`, `|${head.map(() => "---").join("|")}|`, ...rows.map((r) => `| ${r.join(" | ")} |`)].join("\n")
const list = (items: string[], last: string) =>
  items.length > 1 ? `${items.slice(0, -1).join(", ")} ${last} ${items.at(-1)}` : (items[0] ?? "")
const refName = (node: Schema) => node.$ref?.slice("#/$defs/".length)

// type names what a value takes, linking every definition with a section of its own
function type(node: Schema): string {
  const ref = refName(node)
  // Link a referenced definition by its name
  if (ref) return link(ref)
  // Show a constant as its value
  if (node.const !== undefined) return code(node.const)
  const choices = node.oneOf ?? node.anyOf
  // Name each form a value takes one of
  if (choices && !node.type) return list(choices.filter((c) => c.type !== "null").map(type), "or")
  // Name a list by what it holds
  if (node.type === "array") return `list of ${type(node.items ?? {})}`
  const kind = [node.type ?? ""].flat().filter((t) => t !== "null")[0] ?? ""
  // Call a string text
  if (kind === "string") return "text"
  // Name a number's range by both its ends
  if (node.minimum !== undefined && node.maximum !== undefined) return `${kind} from ${node.minimum} to ${node.maximum}`
  // Name a number's range by its lowest value
  if (node.minimum !== undefined) return `${kind} from ${node.minimum}`
  return kind
}

// groups names the fields of which exactly one is given, from every group of alternatives in the object
const groups = (node: Schema) =>
  [node, ...(node.allOf ?? [])]
    .map((n) => (n.oneOf ?? []).map((c) => c.required ?? []).flat())
    .filter((names) => names.length > 1)

// fields writes the table of an object's fields, with what each takes and whether it is required
function fields(node: Schema): string[] {
  const required = new Set(node.required ?? [])
  const rows = Object.entries(node.properties ?? {})
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([name, prop]) => [code(name), type(prop), required.has(name) ? "yes" : "", about(prop)])
  const lines = [table(["Field", "Takes", "Required", "Description"], rows)]
  // Name each group of fields that takes exactly one
  for (const names of groups(node)) lines.push("", `Takes exactly one of ${list(names.map(code), "or")}.`)
  return lines
}

// about reads a field's own description, else the one of the definition it takes
const about = (prop: Schema) => prose(prop.description ?? defs[refName(prop) ?? ""]?.description)

// value writes the section of a value type: its rules, the values it lists, the patterns it matches and examples
function value(node: Schema): string[] {
  const lines: string[] = []
  const named = (node.anyOf ?? []).find((c) => c.enum)?.enum
  // List the named values a value takes
  if (named) lines.push("", "Named keys:", "", named.map(code).join(", "))
  const patterns = [node, ...(node.anyOf ?? [])].filter((n) => n.pattern).map((n) => n.pattern!)
  // Show the value's examples
  if (node.examples?.length) lines.push("", `Example${node.examples.length > 1 ? "s" : ""}:`, "", "```text", ...node.examples.map(String), "```")
  // Show each pattern the value matches
  for (const pattern of patterns) lines.push("", "Matches:", "", "```text", pattern, "```")
  const refused = node.not?.enum
  // Name the values a recording reserves for itself
  if (refused) lines.push("", `Never ${list(refused.map(code), "or")}, which every recording marks itself.`)
  return lines
}

// section writes the heading of a definition with its description and its fields or rules
function section(name: string): string[] {
  const node = defs[name]
  const lines = ["", `## ${name}`]
  // Lead with the definition's description
  if (node.description) lines.push("", prose(node.description))
  // Name the forms of a definition that takes one of several
  if (node.oneOf && !node.type) {
    lines.push("", `Takes ${type(node)}.`)
    return lines
  }
  // Lay out an object as its fields
  if (node.type === "object") return [...lines, "", ...fields(node)]
  return [...lines, ...value(node)]
}

// reach gathers every definition a schema node leads to, in the order it is first met
function reach(node: Schema, seen: string[]): void {
  const ref = refName(node)
  // Follow a reference to its definition once
  if (ref) {
    // Keep a definition already gathered or read in place as it stands
    if (seen.includes(ref) || ref in inline) return
    seen.push(ref)
    return reach(defs[ref], seen)
  }
  const children = [
    ...Object.values(node.properties ?? {}),
    ...(node.items ? [node.items] : []),
    ...(node.oneOf ?? []),
    ...(node.anyOf ?? []),
    ...(node.allOf ?? []),
  ]
  // Gather the definitions below each child
  for (const child of children) reach(child, seen)
}

// The steps make one table, one row per step named by its key
const steps = (tape.$defs?.Step.oneOf ?? []).map((variant) => {
  const [key, prop] = Object.entries(variant.properties ?? {})[0]
  return [code(key), type(prop), prose(variant.description)]
})

// Every definition a tape or its steps use, then the ones only an edit file adds, each group sorted by name
const seen: string[] = []
reach({ oneOf: [tape, ...(tape.$defs?.Step.oneOf ?? [])] }, seen)
const tapeDefs = [...seen].sort()
reach(edit, seen)
const editDefs = seen.slice(tapeDefs.length).sort()

const page = [
  "---",
  "title: Configuration",
  "description: Every field of a tape and of an edit file.",
  `lastmod: "${lastmod}"`,
  "---",
  "",
  "A tape is a YAML file that names the video it records and the steps that happen on screen. An edit file places chapters, captions, speed-ups and zooms against the marks of a recording. Each section here comes from the JSON schema taperec ships for that file, which editors read for completion and checks.",
  "",
  "## Tape",
  "",
  prose(tape.description),
  "",
  "```yaml title=\"hello.yaml\"",
  readFileSync(example, "utf8").trimEnd(),
  "```",
  "",
  ...fields(tape),
  "",
  "## Steps",
  "",
  "Each step is a map with one key, the step's name.",
  "",
  table(["Step", "Takes", "Description"], steps),
  ...tapeDefs.flatMap(section),
  "",
  "## Edit file",
  "",
  prose(edit.description),
  "",
  ...fields(edit),
  ...editDefs.flatMap(section),
]

writeFileSync(out, `${page.join("\n").trimEnd()}\n`)
