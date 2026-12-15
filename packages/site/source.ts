const files = [
    'package.json',
    'bun.lock',
    'tsconfig.json',
    'astro.config.ts',
    'cloudflare.config.ts',
    'panda.config.ts',
    'site.test.ts',
    'source.ts',
]
for (const path of new Bun.Glob('{src,public}/**/*').scanSync()) files.push(path)
const source = Object.fromEntries(files.map((path) => [path, Bun.file(path)]))
const archive = new Bun.Archive(source, { compress: 'gzip' })
await Bun.write('dist/site-source.tar.gz', await archive.bytes())
