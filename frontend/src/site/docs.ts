// Reads the repository's Markdown and OpenAPI document while the site is built. Only getStaticProps may import it.
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { Marked, type Tokens } from 'marked';
import { GITHUB } from './links';
import styles from './site.module.css';

const repository = path.resolve(process.cwd(), '..');

/** Pages made from a Markdown file: the address after /docs/, the file, and how the page is listed. */
export const DOCS = [
  { slug: 'cli', file: 'docs/CLI.md', title: 'Command line', description: 'Install the browser command, sign in, and control a browser from a shell.' },
  { slug: 'api', file: 'docs/API.md', title: 'Interface API guide', description: 'Start real browsers, show them live, keep their recordings and read the web from your own interface, app or script.' },
  { slug: 'rust', file: 'crates/client/README.md', title: 'Rust client', description: 'The Silicon Browser API for Rust, with types, renewed sign-ins and safe retries.' },
  { slug: 'interfaces/watch-and-take-over', file: 'docs/interfaces/watch-and-take-over.md', title: 'Watch and take over', description: 'Show a person what a Silicon does in a browser, and let them step in.' },
  { slug: 'interfaces/stay-signed-in', file: 'docs/interfaces/stay-signed-in.md', title: 'Stay signed in', description: 'Sign in to a website once, and let the right people and Silicons use that sign-in later.' },
  { slug: 'interfaces/research', file: 'docs/interfaces/research.md', title: 'Research', description: 'Search the web and read many pages without opening a browser.' },
] as const;

export type Heading = { id: string; text: string };
export type DocPage = { slug: string; title: string; description: string; html: string; headings: Heading[]; source: string };

const escape = (text: string) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const plain = (html: string) => html.replace(/<[^>]+>/g, '').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, '&');
/** GitHub's rule for heading ids, so links written for GitHub work here too. */
const slugOf = (text: string) => text.trim().toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, '').replace(/\s/g, '-');

/** Links between the repository's files become links between pages, or go to the file on GitHub. */
export function resolveLink(href: string, file: string): string {
  if (/^[a-z][a-z0-9+.-]*:/i.test(href) || href.startsWith('#') || href.startsWith('/')) return href;
  const [target = '', hash] = href.split('#');
  const resolved = path.posix.normalize(path.posix.join(path.posix.dirname(file), target));
  const anchor = hash ? `#${hash}` : '';
  if (resolved === 'docs/openapi.json') return '/docs/openapi.json';
  const page = DOCS.find(doc => doc.file === resolved);
  return page ? `/docs/${page.slug}${anchor}` : `${GITHUB}/blob/main/${resolved}${anchor}`;
}

function codeHtml({ text, lang }: { text: string; lang?: string }): string {
  const title = { sh: 'Shell', js: 'JavaScript', json: 'JSON', rust: 'Rust', http: 'HTTP', toml: 'TOML' }[(lang ?? '').split(/[\s,]/)[0] ?? ''] ?? 'Text';
  const lines = text.split('\n').map(line => /^\s*(#(?!\[)|\/\/)/.test(line) ? `<span data-quiet>${escape(line)}</span>` : escape(line)).join('\n');
  return `<figure class="${styles.code}"><figcaption><span>${title}</span><span></span><button type="button" class="${styles.copyButton}" data-copy="${escape(text)}"><span>Copy</span></button></figcaption><pre tabindex="0"><code>${lines}\n</code></pre></figure>`;
}

export function render(markdown: string, file: string): { html: string; headings: Heading[] } {
  const headings: Heading[] = [];
  const used = new Map<string, number>();
  const marked = new Marked({
    gfm: true,
    renderer: {
      heading({ tokens, depth }: Tokens.Heading) {
        const html = this.parser.parseInline(tokens);
        const base = slugOf(plain(html)), seen = used.get(base) ?? 0;
        used.set(base, seen + 1);
        const id = seen ? `${base}-${seen}` : base;
        if (depth === 2) headings.push({ id, text: plain(html) });
        return depth === 1 ? `<h1>${html}</h1>` : `<h${depth} id="${id}"><a href="#${id}">${html}</a></h${depth}>`;
      },
      link({ href, tokens }: Tokens.Link) {
        const target = resolveLink(href, file);
        return `<a href="${escape(target)}"${/^https?:/.test(target) ? ' target="_blank" rel="noopener noreferrer"' : ''}>${this.parser.parseInline(tokens)}</a>`;
      },
      code: codeHtml,
      table(token: Tokens.Table) {
        const cells = (row: Tokens.TableCell[], tag: 'th' | 'td') => `<tr>${row.map(cell => `<${tag}>${this.parser.parseInline(cell.tokens)}</${tag}>`).join('')}</tr>`;
        const named = token.header.some(cell => cell.text.trim());
        return `<div class="${styles.table}" tabindex="0"><table>${named ? `<thead>${cells(token.header, 'th')}</thead>` : ''}<tbody>${token.rows.map(row => cells(row, 'td')).join('')}</tbody></table></div>`;
      },
    },
  });
  return { html: marked.parse(markdown, { async: false }), headings };
}

export async function docPage(slug: string): Promise<DocPage> {
  const doc = DOCS.find(item => item.slug === slug);
  if (!doc) throw new Error(`No documentation page is called ${slug}`);
  const { html, headings } = render(await readFile(path.join(repository, doc.file), 'utf8'), doc.file);
  return { slug, title: doc.title, description: doc.description, html, headings, source: `${GITHUB}/blob/main/${doc.file}` };
}

// ---------- API reference ----------
type Schema = { $ref?: string; type?: string | string[]; description?: string; properties?: Record<string, Schema>; required?: string[]; items?: Schema; enum?: unknown[]; const?: unknown; anyOf?: Schema[]; oneOf?: Schema[]; allOf?: Schema[]; default?: unknown; maxLength?: number; minimum?: number; maximum?: number; maxItems?: number; format?: string };
type Parameter = { name: string; in: string; required?: boolean; description?: string; schema: Schema };
type Media = { content?: { 'application/json'?: { schema?: Schema; example?: unknown } } };
type Operation = { operationId: string; summary?: string; description?: string; tags?: string[]; parameters?: Parameter[]; requestBody?: Media; responses: Record<string, Media & { description?: string }>; security?: unknown[] };
export type OpenApi = { info: { title: string; version: string }; tags: { name: string }[]; paths: Record<string, Record<string, Operation>>; components: { schemas: Record<string, Schema> } };

export type Field = { name: string; type: string; note: string; required: boolean };
export type ReferenceOperation = { id: string; method: string; path: string; summary: string; description: string; open: boolean; parameters: Field[]; body: Field[]; request: string; answer: string; errors: { status: string; codes: { code: string; text: string }[] }[] };
export type ReferenceGroup = { id: string; name: string; operations: ReferenceOperation[] };

const inline = (text: string) => new Marked().parseInline(text, { async: false });

export function reference(document: OpenApi): ReferenceGroup[] {
  const schemas = document.components.schemas;
  const follow = (schema: Schema): Schema => schema.$ref ? { ...schemas[schema.$ref.split('/').at(-1)!], ...(schema.description ? { description: schema.description } : {}) } : schema;
  const typeOf = (schema: Schema): string => {
    const real = follow(schema);
    const options = real.anyOf ?? real.oneOf;
    if (options) {
      const values = options.map(option => follow(option));
      if (values.every(value => value.const !== undefined)) return values.map(value => JSON.stringify(value.const)).join(' | ');
      return [...new Set(values.filter(value => value.type !== 'null').map(typeOf))].join(' or ');
    }
    if (real.enum) return real.enum.map(value => JSON.stringify(value)).join(' | ');
    const types = [real.type ?? 'object'].flat().filter(type => type !== 'null');
    return types.map(type => type === 'array' ? `list of ${real.items ? typeOf(real.items) : 'values'}` : type).join(' or ');
  };
  const note = (schema: Schema): string => {
    const real = follow(schema);
    const limits = [
      real.maxLength !== undefined && `At most ${real.maxLength.toLocaleString('en-US')} characters.`,
      real.maximum !== undefined && (real.minimum !== undefined ? `${real.minimum} to ${real.maximum}.` : `At most ${real.maximum}.`),
      real.maxItems !== undefined && `At most ${real.maxItems.toLocaleString('en-US')}.`,
      real.default !== undefined && real.default !== null && `\`${JSON.stringify(real.default)}\` unless set.`,
    ].filter(Boolean);
    return inline([real.description, ...limits].filter(Boolean).join(' '));
  };
  const fields = (schema?: Schema): Field[] => {
    if (!schema) return [];
    const real = follow(schema);
    return Object.entries(real.properties ?? {}).map(([name, value]) => ({ name, type: typeOf(value), note: note(value), required: real.required?.includes(name) ?? false }));
  };
  const json = (value: unknown) => value === undefined ? '' : JSON.stringify(value, null, 2);

  return document.tags.map(({ name }) => ({
    id: slugOf(name), name,
    operations: Object.entries(document.paths).flatMap(([route, methods]) => Object.entries(methods)
      .filter(([, operation]) => operation.tags?.includes(name))
      .map(([method, operation]): ReferenceOperation => {
        const body = operation.requestBody?.content?.['application/json'];
        const failures = Object.entries(operation.responses).filter(([status]) => !status.startsWith('2'));
        return {
          id: operation.operationId, method: method.toUpperCase(), path: route,
          summary: operation.summary ?? operation.operationId, description: inline(operation.description ?? ''),
          open: Array.isArray(operation.security) && operation.security.length === 0,
          parameters: (operation.parameters ?? []).map(item => ({ name: item.name, type: `${typeOf(item.schema)} · ${item.in}`, note: inline(item.description ?? ''), required: item.required ?? false })),
          body: fields(body?.schema), request: json(body?.example),
          answer: json(Object.entries(operation.responses).find(([status]) => status.startsWith('2'))?.[1].content?.['application/json']?.example),
          errors: failures.map(([status, failure]) => ({ status, codes: [...(failure.description ?? '').matchAll(/^- `([a-z_]+)`: (.+)$/gm)].map(([, code = '', text = '']) => ({ code, text: inline(text) })) })),
        };
      })),
  })).filter(group => group.operations.length);
}

export async function referenceGroups(): Promise<ReferenceGroup[]> {
  return reference(JSON.parse(await readFile(path.join(repository, 'docs/openapi.json'), 'utf8')) as OpenApi);
}
