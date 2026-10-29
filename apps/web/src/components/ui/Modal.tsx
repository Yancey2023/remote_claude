import { useEffect, useRef, type CSSProperties, type ReactNode } from 'react';
import { theme } from './theme';
export function Modal({
  label,
  onClose,
  children,
  style,
}: {
  label: string;
  onClose: () => void;
  children: ReactNode;
  style?: CSSProperties;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const dialog = ref.current!;
    if (dialog.showModal) dialog.showModal();
    else dialog.setAttribute('open', '');
    return () => {
      if (dialog.close) dialog.close();
      previous?.focus();
    };
  }, []);
  return (
    <dialog
      ref={ref}
      aria-label={label}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
      style={{
        border: 0,
        padding: 0,
        background: 'transparent',
        color: theme.text,
        maxWidth: '95vw',
        maxHeight: '90dvh',
      }}
    >
      <div
        style={{
          background: theme.panel,
          border: `1px solid ${theme.border}`,
          borderRadius: '12px',
          padding: '1.5rem',
          width: 'min(85vw, 650px)',
          boxSizing: 'border-box',
          ...style,
        }}
      >
        {children}
      </div>
    </dialog>
  );
}
