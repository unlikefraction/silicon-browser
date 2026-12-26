// `next dev` runs code from strings, and keeps a connection open to reload the page. A build with this fails its check.
const developing = process.env.NODE_ENV === 'development';

/** The security policy of every page. `connect` is what a page may call: nothing ('none'), or Browser's backend. */
export const policy = connect => `default-src 'none'; script-src 'self'${developing ? " 'unsafe-eval' 'unsafe-inline'" : ''}; style-src 'self' 'unsafe-inline'; font-src 'self'; connect-src ${developing ? `'self' ${connect.replace("'none'", '')}` : connect}; img-src 'self' data:; frame-src https:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'`;
