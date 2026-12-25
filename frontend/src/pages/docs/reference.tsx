import type { GetStaticProps } from 'next';
import { referenceGroups, type Field, type ReferenceGroup } from '@/site/docs';
import { DocsLayout } from '@/site/DocsLayout';
import { API } from '@/site/links';
import { Code, Meta } from '@/site/parts';
import styles from '@/site/site.module.css';

export const config = { unstable_runtimeJS: false };

export const getStaticProps: GetStaticProps<{ groups: ReferenceGroup[] }> = async () => ({ props: { groups: await referenceGroups() } });

function Fields({ title, fields }: { title: string; fields: Field[] }) {
  if (!fields.length) return null;
  return <><h4>{title}</h4><dl className={styles.fields}>{fields.map(field => <div key={field.name}>
    <dt><code>{field.name}</code>{field.required && <em>required</em>}<span>{field.type}</span></dt>
    <dd dangerouslySetInnerHTML={{ __html: field.note }} />
  </div>)}</dl></>;
}

export default function Reference({ groups }: { groups: ReferenceGroup[] }) {
  return <DocsLayout current="/docs/reference" headings={groups.map(({ id, name }) => ({ id, text: name }))}>
    <Meta path="/docs/reference" title="API reference · Silicon Browser" description="Every operation of the Silicon Browser API, with its fields, errors and an example. Made from the OpenAPI 3.1 document." />
    <h1>API reference</h1>
    <p>The base URL is <code>{API}/api/v1</code>. Send <code>Authorization: Bearer ACCESS_TOKEN</code> with every request, unless an operation says otherwise. The <a href="/docs/api">guide</a> explains sign-in, permissions and retries. For tools there is <a href="/docs/openapi.json">openapi.json</a>.</p>
    {groups.map(group => <section key={group.id}>
      <h2 id={group.id}><a href={`#${group.id}`}>{group.name}</a></h2>
      <div className={styles.operations}>{group.operations.map(operation => <details key={operation.id} id={operation.id} name="operation">
        <summary><b data-method={operation.method}>{operation.method}</b><code>{operation.path.replace('/api/v1', '')}</code><span>{operation.summary}</span></summary>
        <div>
          <p dangerouslySetInnerHTML={{ __html: operation.description }} />
          {operation.open && <p><em>Needs no access token.</em></p>}
          <Fields title="Parameters" fields={operation.parameters} />
          <Fields title="Body" fields={operation.body} />
          {operation.request && <Code title={`${operation.method} ${operation.path}`} code={operation.request} copy />}
          {operation.answer && <Code title="Answer" code={operation.answer} />}
          <h4>Errors</h4>
          <dl className={styles.fields}>{operation.errors.flatMap(({ status, codes }) => codes.map(({ code, text }) => <div key={`${status}-${code}`}><dt><code>{code}</code><span>{status}</span></dt><dd dangerouslySetInnerHTML={{ __html: text }} /></div>))}</dl>
        </div>
      </details>)}</div>
    </section>)}
  </DocsLayout>;
}
