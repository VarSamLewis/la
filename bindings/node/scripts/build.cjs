// Build directly with Cargo so no global napi CLI is required.
const { spawnSync } = require('node:child_process');
const { copyFileSync } = require('node:fs');
const path = require('node:path');

const directory = path.resolve(__dirname, '..');
const options = new Set(process.argv.slice(2));
for (const option of options) {
  if (!['--dev', '--system-duckdb', '--sqlite-only'].includes(option)) {
    throw new Error(`Unknown build option: ${option}`);
  }
}
if (options.has('--sqlite-only') && options.has('--system-duckdb')) {
  throw new Error('--sqlite-only and --system-duckdb cannot be combined');
}
const args = ['build', '--manifest-path', path.join(directory, 'Cargo.toml'), '--message-format=json-render-diagnostics'];
if (!options.has('--dev')) args.push('--release');
if (options.has('--sqlite-only')) {
  args.push('--no-default-features', '--features', 'sqlite-backend');
} else if (options.has('--system-duckdb')) {
  args.push('--no-default-features', '--features', 'sqlite-backend,duckdb-system');
}
const result = spawnSync('cargo', args, {
  cwd: directory,
  encoding: 'utf8',
  stdio: ['inherit', 'pipe', 'inherit'],
  maxBuffer: 32 * 1024 * 1024,
});
if (result.error) throw result.error;
if (result.status !== 0) process.exit(result.status ?? 1);
const artifact = result.stdout.split('\n').filter(Boolean).map(line => JSON.parse(line)).find(
  message => message.reason === 'compiler-artifact' && message.target.name === 'la_node'
    && message.target.crate_types.includes('cdylib')
);
const library = artifact?.filenames.find(filename => /\.(so|dylib|dll)$/.test(filename));
if (!library) throw new Error('Cargo did not report the La native addon artifact');
copyFileSync(library, path.join(directory, 'la.node'));
console.log('Built bindings/node/la.node');
