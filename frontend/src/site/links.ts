export const SITE = 'https://browser.teamofsilicons.com';
export const API = 'https://backend.browser.teamofsilicons.com';
export const GITHUB = 'https://github.com/unlikefraction/silicon-browser';
export const APP = '/sessions';

/** The pages in the bar at the top, in order. */
export const NAV = [
  { href: '/poweruser', label: 'Power users' },
  { href: '/enterprise', label: 'Enterprise' },
  { href: '/developers', label: 'Developers' },
  { href: '/docs', label: 'Docs' },
] as const;

export type NavHref = (typeof NAV)[number]['href'];
