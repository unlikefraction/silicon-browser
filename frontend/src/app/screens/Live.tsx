import { useCallback, useEffect, useRef, useState } from 'react';
import { Maximize2, MonitorPlay } from 'lucide-react';
import { Button } from '@teamofsilicons/silicon-ui/button';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { CopyButton } from '@teamofsilicons/silicon-ui/copy-button';
import { EmptyState } from '@teamofsilicons/silicon-ui/empty-state';
import { PageBar } from '@teamofsilicons/silicon-ui/page-bar';
import { left } from '@/lib/format';
import { Problem, Status, styles, useNow } from '../parts';
import * as resources from '../resources';
import { paths } from '../router';
import { useApi, useWorkspace } from '../workspace';
import { EndSession } from './Session';
import { isLive } from './Sessions';

/** The browser itself, to watch, click and type in. */
export function Live({ id }: { id: string }) {
  const workspace = useWorkspace(), now = useNow();
  const [url, setUrl] = useState(''), [error, setError] = useState<unknown>(null), [invited] = useState(() => workspace.isInvited(id));
  // An invited visitor can read the session only once the invitation has been used.
  const { data: item, error: unknown, refresh } = useApi(invited && !url && !error ? null : resources.session(id), 10_000);
  const [asked, setAsked] = useState(() => workspace.mayOpen(undefined, id));
  const [ending, setEnding] = useState(false), [painted, setPainted] = useState(false), [fullscreen, setFullscreen] = useState(false);
  const frame = useRef<HTMLIFrameElement>(null);
  const may = asked || workspace.mayOpen(item, id), over = !!item && !isLive(item, now);

  const open = useCallback(() => { setError(null); workspace.openLive(id).then(setUrl, setError); }, [workspace, id]);
  useEffect(() => workspace.holdLive(id), [workspace, id]);
  useEffect(() => { if (may && !over) open(); }, [may, over, open]);
  useEffect(() => { setFullscreen(document.fullscreenEnabled); }, []);
  useEffect(() => { document.title = `${item?.name ?? 'Live'} · Silicon Browser`; }, [item?.name]);

  return <div className={styles.live}>
    <PageBar title={item?.name ?? 'Live view'} parent={{ label: 'Session', href: paths.session(id) }} actions={item && !over && <>
      <Status tone="live">{left(item.expires_at, now)}</Status>
      {url && fullscreen && <Button size="sm" variant="ghost" aria-label="Full screen" onClick={() => void frame.current?.requestFullscreen().catch(() => {})}><Maximize2 size={16} aria-hidden="true" /></Button>}
      <Button size="sm" variant="secondary" onClick={() => setEnding(true)}>End session</Button>
    </>} />
    <div className={styles.stage}>
      {over ? <EmptyState icon={<MonitorPlay size={20} />} title="This session is over" description="The recording appears on the session's page once it is ready." action={<ButtonLink href={paths.session(id)}>Open the session</ButtonLink>} />
        : error || (unknown && !item && !may) ? <Problem error={error ?? unknown} what="the live view" retry={() => { void refresh(); open(); }} />
        : !may ? <EmptyState icon={<MonitorPlay size={20} />} title="Watch this browser live?" description="You can click and type in it too. Opening it adds you to the session, so you can still see it and its recording later."
          action={<Button onClick={() => setAsked(true)}>Open live view</Button>} />
        : <>
          {!painted && <p className={styles.connecting} role="status">Connecting to the browser</p>}
          {/* These attributes are a security contract: the viewer runs on its own origin, sends no address, and gets nothing more. */}
          {url && <iframe ref={frame} className={styles.frame} title="Live browser" src={url} onLoad={() => setPainted(true)} referrerPolicy="no-referrer" sandbox="allow-scripts allow-same-origin allow-forms allow-popups" allow="clipboard-read; clipboard-write; fullscreen" />}
        </>}
    </div>
    {item && !over && <p className={styles.strip}><span>Your agent uses it with</span><code>browser run {id} "snapshot -i"</code><CopyButton iconOnly variant="plain" value={`browser run ${id} "snapshot -i"`} label="Copy command" /></p>}
    {item && <EndSession item={item} open={ending} onOpenChange={setEnding} />}
  </div>;
}
