import type { ButtonHTMLAttributes } from 'react';
import { theme } from './theme';
export function Button({
  style,
  type = 'button',
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button
      type={type}
      {...props}
      style={{
        borderRadius: theme.radius,
        cursor: props.disabled ? 'not-allowed' : 'pointer',
        color: theme.text,
        ...style,
      }}
    />
  );
}
