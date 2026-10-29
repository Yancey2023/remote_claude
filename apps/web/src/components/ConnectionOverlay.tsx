import { useAuthStore } from '../stores/authStore';
import { useTerminalStore } from '../stores/terminalStore';
import { useI18n } from '../i18n';

export function ConnectionOverlay() {
  const { t } = useI18n();
  const logout = useAuthStore((s) => s.logout);
  const error = useTerminalStore((s) => s.error);
  const ws = useTerminalStore((s) => s.ws);
  const stopped = ws?.phase === 'closed' && error;
  const wsConnected = useTerminalStore((s) => s.wsConnected);
  const connected = useTerminalStore((s) => s.connected);
  const deviceId = useTerminalStore((s) => s.deviceId);

  // Only show on terminal page when a connection was attempted but not established
  const show = !connected && !wsConnected && deviceId !== null;

  if (!show) return null;

  return (
    <div
      style={{
        position: 'fixed',
        top: 0,
        left: 0,
        right: 0,
        bottom: 0,
        background: 'rgba(15, 15, 35, 0.9)',
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        zIndex: 1000,
      }}
    >
      <div
        style={{
          width: '48px',
          height: '48px',
          border: '4px solid #16213e',
          borderTopColor: '#e94560',
          borderRadius: '50%',
          animation: 'spin 0.8s linear infinite',
          marginBottom: '1rem',
        }}
      />
      <p style={{ color: '#a0a0a0', fontSize: '0.9rem' }}>{stopped ? error : t('connecting')}</p>
      {stopped && <button onClick={logout}>{t('signIn')}</button>}
      <style>{`
        @keyframes spin {
          to { transform: rotate(360deg); }
        }
      `}</style>
    </div>
  );
}
