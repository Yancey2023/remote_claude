import type { TabProps } from './types';
import { useResource } from '../../api/useResource';
import { useState } from 'react';
import { apiClient } from '../../api/client';
import { translate } from '../../i18n';

import { styles } from './styles';
const loadRecords = () => apiClient.listAllDevices();
export function DevicesTab({ t, tf, isMobile }: TabProps) {
  const {
    data: devices,
    loading,
    failed,
    refresh: fetchDevices,
  } = useResource('admin-devices', loadRecords);
  const [error, setError] = useState<string | null>(null);

  const handleDelete = async (id: string, name: string) => {
    if (!window.confirm(tf('adminDeviceDeleteConfirm', { name, id }))) return;
    try {
      await apiClient.adminDeleteDevice(id);
      await fetchDevices();
    } catch {
      setError(translate('adminDeviceDeleteFailed'));
    }
  };

  return (
    <div>
      {(error || failed) && (
        <div style={styles.error}>{error ?? translate('fetchAllDevicesFailed')}</div>
      )}
      {loading && <p style={{ color: '#666', fontSize: '0.85rem' }}>{t('loadingDevices')}</p>}
      {!loading && devices.length === 0 && (
        <p style={{ color: '#666', fontSize: '0.85rem' }}>{t('noDevices')}</p>
      )}
      {devices.length > 0 && (
        <div style={{ overflowX: 'auto' }}>
          <table style={styles.table}>
            <thead>
              <tr>
                <th style={styles.th}>{t('deviceId')}</th>
                <th style={styles.th}>{t('deviceName')}</th>
                <th style={styles.th}>{t('version')}</th>
                <th style={styles.th}>{t('status')}</th>
                <th style={styles.th}>{t('lastSeen')}</th>
                <th style={styles.th}>{t('registeredAt')}</th>
                <th style={styles.th}>{t('user')}</th>
                <th style={styles.th}>{t('actions')}</th>
              </tr>
            </thead>
            <tbody>
              {devices.map((d) => (
                <tr key={d.id}>
                  <td style={styles.tdMono}>{d.id}</td>
                  <td style={styles.td}>{d.name}</td>
                  <td style={styles.td}>{d.version}</td>
                  <td style={styles.td}>
                    <span style={{ display: 'flex', gap: '0.3rem', alignItems: 'center' }}>
                      <span
                        style={{
                          ...styles.badge,
                          ...(d.online ? styles.badgeOnline : styles.badgeOffline),
                        }}
                      >
                        {d.online ? t('online') : t('offline')}
                      </span>
                      {d.busy && (
                        <span style={{ ...styles.badge, ...styles.badgeBusy }}>{t('busy')}</span>
                      )}
                    </span>
                  </td>
                  <td style={{ ...styles.td, color: '#65719c', fontSize: '0.78rem' }}>
                    {new Date(d.last_seen * 1000).toLocaleString()}
                  </td>
                  <td style={{ ...styles.td, color: '#65719c', fontSize: '0.78rem' }}>
                    {new Date(d.registered_at * 1000).toLocaleString()}
                  </td>
                  <td style={styles.td}>{d.username || d.user_id}</td>
                  <td style={styles.td}>
                    <button
                      style={{ ...styles.actionBtn, ...styles.deleteBtn }}
                      onClick={() => handleDelete(d.id, d.name)}
                    >
                      {t('delete')}
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
