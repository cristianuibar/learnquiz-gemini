import { execFileSync } from 'node:child_process'
import { readFileSync, writeFileSync } from 'node:fs'

const cargo = JSON.parse(execFileSync('cargo', ['metadata', '--locked', '--all-features', '--format-version', '1'], {
  maxBuffer: 32 * 1024 * 1024,
}))
const locked = readFileSync('Cargo.lock', 'utf8').match(/^\[\[package\]\]$/gm)
if (cargo.packages.length !== locked.length) throw new Error('Cargo metadata does not cover Cargo.lock')

const crates = cargo.packages.filter(pkg => pkg.source)
const npm = Object.entries(JSON.parse(readFileSync('package-lock.json', 'utf8')).packages)
  .filter(([path]) => path)
  .map(([path, pkg]) => ({ ...pkg, name: pkg.name ?? path.split('node_modules/').at(-1) }))

function table(packages) {
  const rows = packages.map(({ name, version, license }) => {
    if (!name || !version || !license) throw new Error(`Incomplete package metadata for ${name}@${version}`)
    return `| \`${name}\` | \`${version}\` | ${license} |`
  })
  return ['| Package | Version | Declared license |', '| --- | --- | --- |', ...new Set(rows.sort())].join('\n')
}

writeFileSync('docs/credits.md', `# Credits

## Original work

Cristian Uibar started LearnQuiz Gemini on 1 January 2027 during the *Build the future with the Gemini API* hackathon. It is a new, smaller, Gemini-first take on his earlier [LearnQuiz idea](https://github.com/cristianuibar/learnquiz). No code was copied from that repository. The original implementation is available under the [MIT license](../LICENSE).

## Third-party dependencies

The tables list each public package and version in both lockfiles, including transitive, development, optional and platform-specific dependencies. Each package retains its own license.

Run \`node scripts/credits.mjs\` from the repository root to regenerate this file. Cargo may need to download uncached crates.

### Rust · [Cargo.lock](../Cargo.lock)

${table(crates)}

### npm · [package-lock.json](../package-lock.json)

${table(npm)}
`)
