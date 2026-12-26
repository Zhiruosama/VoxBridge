import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';

interface Anchor {
  id: string;
  offset: number;
  element?: HTMLElement;
}

/** Articles stack vertically. Inline anchors within a paragraph can wrap or share a row. */
export function visibleAnchor(node: HTMLElement): Anchor | null {
  const top = node.getBoundingClientRect().top;
  const groups = node.querySelectorAll<HTMLElement>('.caption-group');
  let start = 0;
  let end = groups.length;
  while (start < end) {
    const mid = (start + end) >>> 1;
    if (groups[mid].getBoundingClientRect().bottom <= top) start = mid + 1;
    else end = mid;
  }
  for (let index = start; index < groups.length; index++) {
    for (const element of groups[index].querySelectorAll<HTMLElement>('[data-caption-id]')) {
      const bounds = element.getBoundingClientRect();
      if (bounds.bottom > top)
        return { id: element.dataset.captionId!, offset: bounds.top - top, element };
    }
  }
  return null;
}

export function restoreAnchor(node: HTMLElement, saved: Anchor): Anchor | null {
  // A translation or layout switch can move the ID to a different span.
  const element =
    saved.element?.dataset.captionId === saved.id && node.contains(saved.element)
      ? saved.element
      : node.querySelector<HTMLElement>(`[data-caption-id="${CSS.escape(saved.id)}"]`);
  if (!element) {
    node.scrollTop = 0;
    return visibleAnchor(node);
  }
  const shift =
    element.getBoundingClientRect().top - node.getBoundingClientRect().top - saved.offset;
  if (shift) node.scrollTop += shift;
  return element === saved.element ? saved : { ...saved, element };
}

/** Follow new text until the reader scrolls away or selects content. Keep a visible ID anchored. */
export function useReadingFollow<T extends HTMLElement = HTMLElement>(
  update: unknown,
  sessionId: string | null,
  mode: string,
  active = true,
) {
  const ref = useRef<T>(null);
  const following = useRef(true);
  const [follow, setFollow] = useState(true);
  const anchor = useRef<Anchor | null>(null);
  const frame = useRef(0);
  const previous = useRef({ sessionId, mode });
  const adjusting = useRef(false);
  const setFollowing = useCallback((value: boolean) => {
    following.current = value;
    if (value) anchor.current = null;
    setFollow(value);
  }, []);
  const remember = useCallback(() => {
    const node = ref.current;
    if (!node) return;
    anchor.current = visibleAnchor(node);
  }, []);
  const selected = useCallback(() => {
    const selection = window.getSelection();
    return !!selection && !selection.isCollapsed && !!ref.current?.contains(selection.anchorNode);
  }, []);
  const sync = useCallback(() => {
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(() => {
      const node = ref.current;
      if (!node) return;
      adjusting.current = true;
      if (following.current && !selected()) {
        node.scrollTop = node.scrollHeight;
      } else if (anchor.current) {
        anchor.current = restoreAnchor(node, anchor.current);
      } else remember();
      // Scroll events arrive after layout; ignore only events caused by this adjustment.
      requestAnimationFrame(() => {
        adjusting.current = false;
      });
    });
  }, [remember, selected]);
  useLayoutEffect(() => {
    const changed =
      mode !== previous.current.mode ||
      (sessionId !== null && sessionId !== previous.current.sessionId);
    previous.current = { sessionId: sessionId ?? previous.current.sessionId, mode };
    if (changed) {
      setFollowing(true);
      sync();
    }
  }, [sessionId, mode, setFollowing, sync]);
  useLayoutEffect(sync, [update, sync, active]);
  useEffect(() => {
    const node = ref.current;
    if (!node) return;
    const observer = new ResizeObserver(sync);
    observer.observe(node);
    const selection = () => {
      if (selected()) {
        setFollowing(false);
        remember();
      }
    };
    // User intent wins even if a new snapshot scheduled a scroll on this frame.
    const interact = () => {
      adjusting.current = false;
    };
    node.addEventListener('wheel', interact, { passive: true });
    node.addEventListener('pointerdown', interact);
    document.fonts?.addEventListener('loadingdone', sync);
    document.addEventListener('selectionchange', selection);
    return () => {
      observer.disconnect();
      // Keep the ID for page switches without retaining the detached transcript tree.
      if (anchor.current) anchor.current.element = undefined;
      node.removeEventListener('wheel', interact);
      node.removeEventListener('pointerdown', interact);
      document.fonts?.removeEventListener('loadingdone', sync);
      cancelAnimationFrame(frame.current);
      document.removeEventListener('selectionchange', selection);
    };
  }, [remember, selected, setFollowing, sync, active]);
  function onScroll() {
    if (adjusting.current) return;
    const node = ref.current;
    if (!node) return;
    setFollowing(node.scrollHeight - node.scrollTop - node.clientHeight < 48 && !selected());
    if (!following.current) remember();
  }
  function jumpLatest() {
    window.getSelection()?.removeAllRanges();
    setFollowing(true);
    sync();
  }
  return { ref, follow, onScroll, jumpLatest };
}
