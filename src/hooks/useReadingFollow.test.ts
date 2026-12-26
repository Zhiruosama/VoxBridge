import { afterEach, expect, it, vi } from 'vitest';
import { restoreAnchor, visibleAnchor } from './useReadingFollow';

function caption(id: string, top: number) {
  return {
    dataset: { captionId: id },
    getBoundingClientRect: vi.fn(() => ({ top, bottom: top + 12 })),
  };
}

function pane() {
  const bounds = vi.fn((index: number) => ({ bottom: index * 20 + 20 }));
  const groups = Array.from({ length: 500 }, (_, index) => ({
    getBoundingClientRect: () => bounds(index),
    querySelectorAll: vi.fn(() => [
      caption(`${index}:first`, index * 20),
      caption(`${index}:second`, index * 20 + 8),
    ]),
  }));
  const container = {
    scrollTop: 9992,
    getBoundingClientRect: () => ({ top: 9992 }),
    contains: vi.fn(() => true),
    querySelectorAll: vi.fn(() => groups),
    querySelector: vi.fn(),
  };
  return { node: container as unknown as HTMLElement, container, groups, bounds };
}

afterEach(() => vi.unstubAllGlobals());

it('locates a partly visible paragraph and selects its first visible member', () => {
  const { node, groups, bounds } = pane();
  expect(visibleAnchor(node)).toMatchObject({ id: '499:second', offset: -4 });
  expect(bounds.mock.calls.length).toBeLessThanOrEqual(10);
  expect(groups[498].querySelectorAll).not.toHaveBeenCalled();
  expect(groups[499].querySelectorAll).toHaveBeenCalledOnce();
});

it('keeps the reading offset without rescanning history on each update', () => {
  const { node, container } = pane();
  const saved = visibleAnchor(node)!;
  const element = saved.element!;
  vi.mocked(element.getBoundingClientRect).mockReturnValue({ top: 10008 } as DOMRect);
  expect(restoreAnchor(node, saved)).toBe(saved);
  expect(node.scrollTop).toBe(10012);
  expect(container.querySelectorAll).toHaveBeenCalledOnce();
  expect(container.querySelector).not.toHaveBeenCalled();
});

it('reattaches to a replaced span and falls back to the earliest available text on expiry', () => {
  vi.stubGlobal('CSS', { escape: vi.fn((value: string) => value) });
  const { node, container } = pane();
  const saved = visibleAnchor(node)!;
  const replacement = caption(saved.id, 9988);
  container.contains.mockReturnValue(false);
  container.querySelector.mockReturnValueOnce(replacement);
  const next = restoreAnchor(node, saved)!;
  expect(next.element).toBe(replacement);
  expect(next.id).toBe(saved.id);
  expect(CSS.escape).toHaveBeenCalledWith(saved.id);
  container.querySelectorAll.mockReturnValue([]);
  expect(restoreAnchor(node, next)).toBeNull();
  expect(node.scrollTop).toBe(0);
});
