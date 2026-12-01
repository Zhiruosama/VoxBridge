import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';

/** Portalled so the floating caption's clipping never cuts off the slider. */
export default function SpeechSliderPicker({
  label,
  heading,
  description,
  triggerContent,
  children,
  disabled = false,
  className = '',
}: {
  label: string;
  heading: string;
  description: string;
  triggerContent: ReactNode;
  children: ReactNode;
  disabled?: boolean;
  className?: string;
}) {
  const [open, setOpen] = useState(false);
  const [position, setPosition] = useState({ top: 0, left: 0 });
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!open || !trigger.current || !panel.current) return;
    const anchor = trigger.current.getBoundingClientRect();
    const { width, height } = panel.current.getBoundingClientRect();
    const margin = 12;
    const gap = 8;
    const above = anchor.top - height - gap;
    setPosition({
      left: Math.max(
        margin,
        Math.min(anchor.left + (anchor.width - width) / 2, window.innerWidth - width - margin),
      ),
      top:
        above >= margin
          ? above
          : Math.max(margin, Math.min(anchor.bottom + gap, window.innerHeight - height - margin)),
    });
  }, [open, heading]);
  useEffect(() => {
    if (!open) return;
    panel.current?.querySelector('input')?.focus({ preventScroll: true });
    const dismiss = (event: PointerEvent) => {
      if (
        event.target instanceof Node &&
        !trigger.current?.contains(event.target) &&
        !panel.current?.contains(event.target)
      )
        setOpen(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        setOpen(false);
        trigger.current?.focus();
      }
    };
    const close = () => setOpen(false);
    document.addEventListener('pointerdown', dismiss);
    document.addEventListener('keydown', escape);
    window.addEventListener('resize', close);
    window.addEventListener('scroll', close, true);
    return () => {
      document.removeEventListener('pointerdown', dismiss);
      document.removeEventListener('keydown', escape);
      window.removeEventListener('resize', close);
      window.removeEventListener('scroll', close, true);
    };
  }, [open]);
  return (
    <>
      <button
        ref={trigger}
        type="button"
        className={`speech-slider-trigger ${className}`}
        aria-label={label}
        aria-expanded={open}
        disabled={disabled}
        aria-description={description}
        title={description}
        onClick={() => setOpen((current) => !current)}
      >
        {triggerContent}
      </button>
      {open &&
        createPortal(
          <div
            ref={panel}
            className="speech-slider-popover"
            role="group"
            aria-label={heading}
            style={position}
          >
            <span>{heading}</span>
            {children}
          </div>,
          document.body,
        )}
    </>
  );
}
