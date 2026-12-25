import type { GetStaticPaths, GetStaticProps } from 'next';
import { DOCS, docPage, type DocPage } from '@/site/docs';
import { DocsLayout } from '@/site/DocsLayout';
import { Meta, More } from '@/site/parts';

export const config = { unstable_runtimeJS: false };

export const getStaticPaths: GetStaticPaths = () => ({ paths: DOCS.map(({ slug }) => ({ params: { slug: slug.split('/') } })), fallback: false });

export const getStaticProps: GetStaticProps<DocPage> = async ({ params }) => ({ props: await docPage((params!.slug as string[]).join('/')) });

export default function Doc({ slug, title, description, html, headings, source }: DocPage) {
  return <DocsLayout current={`/docs/${slug}`} headings={headings}>
    <Meta path={`/docs/${slug}`} title={`${title} · Silicon Browser`} description={description} />
    {/* Our own Markdown from this repository, rendered while the site is built. */}
    <div dangerouslySetInnerHTML={{ __html: html }} />
    <More href={source}>Edit this page on GitHub</More>
  </DocsLayout>;
}
