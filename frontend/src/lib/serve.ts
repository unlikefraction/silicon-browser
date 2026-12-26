import type { GetServerSideProps } from 'next';
import { endpoints, type Endpoints } from './endpoints';
import { policy } from './policy.mjs';

/**
 * The dashboard and the sign-in page are the only pages made when they are asked for. They carry this installation's
 * addresses, and may call its backend and nothing else. If an address is unusable, there is no page.
 */
export const withEndpoints: GetServerSideProps<{ endpoints: Endpoints }> = async ({ query, res }) => {
  // For the page, and for the error page if an address is unusable. These addresses can carry a sign-in code or a live
  // invitation, so no copy is kept.
  res.setHeader('Cache-Control', 'no-store');
  res.setHeader('Content-Security-Policy', policy("'none'"));
  // Next.js writes the query into the page. It can hold a one-use sign-in code, and the page reads that from its address.
  for (const name of Object.keys(query)) delete query[name];
  const found = await endpoints(process.env);
  res.setHeader('Content-Security-Policy', policy(found.browser_backend_url));
  res.setHeader('Link', `<${found.browser_backend_url}>; rel=preconnect; crossorigin`);
  return { props: { endpoints: found } };
};
