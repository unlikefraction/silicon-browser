/** The Team of Silicons mark (public/mark.svg), drawn in the current text colour so it follows the theme. */
export function BrandMark({ size = 24, className }: { size?: number; className?: string }) {
  return <svg className={className} width={size} height={size} viewBox="0 0 355 355" fill="currentColor" aria-hidden="true" focusable="false">
    <path d="M0 131.865h91.286v91.287H0zM131.86 0h91.286v91.287H131.86zM263.718 131.865h91.286v91.287h-91.286zM131.86 263.717h91.286v91.287H131.86zM40.569 40.568h91.286v91.287H40.569zM223.139 40.568h91.286v91.287h-91.286zM40.569 223.141h91.286v91.287H40.569zM223.139 223.141h91.286v91.287h-91.286z" />
    <rect width="139.285" height="139.285" transform="matrix(0.7071 -0.7071 0.7071 0.7071 78.569 177.502)" />
  </svg>;
}

/** GitHub's mark. */
export function GitHubMark({ size = 18 }: { size?: number }) {
  return <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true" focusable="false">
    <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82a7.6 7.6 0 0 1 4 0c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8" />
  </svg>;
}
