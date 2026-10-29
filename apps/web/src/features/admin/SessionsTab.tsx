import type { TabProps } from './types';
import { Modal } from '../../components/ui/Modal';
import { Button } from '../../components/ui/Button';
import { useResource } from '../../api/useResource';
import { useState } from 'react';
import { apiClient } from '../../api/client';
import { translate } from '../../i18n';
import type { AdminSessionResponse, SessionDetailResponse } from '../../types/protocol';
import { styles } from './styles';
const loadRecords = () => apiClient.listAllSessions();
export function SessionsTab({ t, tf, isMobile }: TabProps) {
  const {
    data: sessions,
    loading,
    failed,
    refresh: fetchSessions,
  } = useResource('admin-sessions', loadRecords);
  const [error, setError] = useState<string | null>(null);
  const [detailTarget, setDetailTarget] = useState<string | null>(null);
  const [detail, setDetail] = useState<SessionDetailResponse | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);

  const openDetail = async (id: string) => {
    setDetailTarget(id);
    setDetailLoading(true);
    setDetail(null);
    setDetailError(null);
    try {
      const data = await apiClient.getSessionDetail(id);
      setDetail(data);
    } catch {
      setDetailError(translate('fetchSessionDetailFailed'));
    } finally {
      setDetailLoading(false);
    }
  };

  const statusBadge = (s: AdminSessionResponse) => {
    if (s.active) return { ...styles.badge, ...styles.badgeActive, label: t('sessionActive') };
    if (s.closed) return { ...styles.badge, ...styles.badgeClosed, label: t('sessionClosed') };
    return { ...styles.badge, ...styles.badgeClosed, label: t('sessionClosed') };
  };

  return (
    <div>
      {(error || failed) && (
        <div style={styles.error}>{error ?? translate('fetchAllSessionsFailed')}</div>
      )}
      {loading && <p style={{ color: '#666', fontSize: '0.85rem' }}>{t('loadingSessions')}</p>}
      {!loading && sessions.length === 0 && (
        <p style={{ color: '#666', fontSize: '0.85rem' }}>{t('noSessionsYet')}</p>
      )}
      {sessions.length > 0 && (
        <div style={{ overflowX: 'auto' }}>
          <table style={styles.table}>
            <thead>
              <tr>
                <th style={styles.th}>{t('sessionId')}</th>
                <th style={styles.th}>{t('device')}</th>
                <th style={styles.th}>{t('user')}</th>
                <th style={styles.th}>{t('createdAt')}</th>
                <th style={styles.th}>{t('status')}</th>
                <th style={styles.th}>{t('cwd')}</th>
                <th style={styles.th}>{t('actions')}</th>
              </tr>
            </thead>
            <tbody>
              {sessions.map((s) => {
                const badge = statusBadge(s);
                return (
                  <tr key={s.id}>
                    <td style={styles.tdMono}>{s.id}</td>
                    <td style={styles.td}>{s.device_name || s.device_id}</td>
                    <td style={styles.td}>{s.username || s.user_id}</td>
                    <td style={{ ...styles.td, color: '#65719c', fontSize: '0.78rem' }}>
                      {new Date(s.created_at * 1000).toLocaleString()}
                    </td>
                    <td style={styles.td}>
                      <span style={{ ...badge } as React.CSSProperties}>{badge.label}</span>
                    </td>
                    <td style={{ ...styles.td, color: '#65719c' }}>{s.cwd || '-'}</td>
                    <td style={styles.td}>
                      <Button
                        style={{ ...styles.actionBtn, ...styles.primaryBtn }}
                        onClick={() => openDetail(s.id)}
                      >
                        {t('viewDetail')}
                      </Button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      {/* Session Detail Modal */}
      {detailTarget && (
        <Modal
          label={t('sessionDetail')}
          onClose={() => {
            setDetailTarget(null);
            setDetail(null);
          }}
          style={styles.modal}
        >
          <h3 style={styles.modalTitle}>{t('sessionDetail')}</h3>
          {detailLoading && <p style={{ color: '#727ea6', fontSize: '0.85rem' }}>{t('loading')}</p>}
          {detailError && <div style={styles.error}>{detailError}</div>}
          {detail && (
            <div>
              <div
                style={{
                  display: 'grid',
                  gridTemplateColumns: 'auto 1fr',
                  gap: '0.4rem 1rem',
                  fontSize: '0.82rem',
                  marginBottom: '1rem',
                }}
              >
                <span style={{ color: '#727ea6' }}>ID:</span>
                <span style={{ color: '#c8cce0', fontFamily: 'monospace' }}>{detail.id}</span>
                <span style={{ color: '#727ea6' }}>{t('device')}:</span>
                <span style={{ color: '#c8cce0' }}>{detail.device_name || detail.device_id}</span>
                <span style={{ color: '#727ea6' }}>{t('user')}:</span>
                <span style={{ color: '#c8cce0' }}>{detail.username || detail.user_id}</span>
                <span style={{ color: '#727ea6' }}>{t('createdAt')}:</span>
                <span style={{ color: '#c8cce0' }}>
                  {new Date(detail.created_at * 1000).toLocaleString()}
                </span>
                <span style={{ color: '#727ea6' }}>{t('status')}:</span>
                <span style={{ color: detail.active ? '#2ecc71' : '#95a5a6' }}>
                  {detail.active ? t('sessionActive') : t('sessionClosed')}
                </span>
                <span style={{ color: '#727ea6' }}>CWD:</span>
                <span style={{ color: '#c8cce0' }}>{detail.cwd || '-'}</span>
              </div>
              <h4 style={{ margin: '0 0 0.5rem 0', fontSize: '0.9rem', color: '#e0e0e0' }}>
                {t('terminalHistory')}
              </h4>
              {detail.history ? (
                <pre style={styles.pre}>{detail.history}</pre>
              ) : (
                <p style={{ color: '#65719c', fontSize: '0.82rem' }}>{t('noHistory')}</p>
              )}
              <div style={{ marginTop: '1rem' }}>
                <Button
                  style={styles.cancelBtn}
                  onClick={() => {
                    setDetailTarget(null);
                    setDetail(null);
                  }}
                >
                  {t('close')}
                </Button>
              </div>
            </div>
          )}
        </Modal>
      )}
    </div>
  );
}
