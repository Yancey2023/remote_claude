import type { TabProps } from './types';
import { Modal } from '../../components/ui/Modal';
import { Button } from '../../components/ui/Button';
import { useResource } from '../../api/useResource';
import { useState } from 'react';
import { apiClient } from '../../api/client';
import { translate } from '../../i18n';

import { styles } from './styles';
const loadRecords = () => apiClient.listUsers();
export function UsersTab({ t, tf, isMobile }: TabProps) {
  const {
    data: users,
    loading,
    failed,
    refresh: fetchUsers,
  } = useResource('admin-users', loadRecords);
  const [error, setError] = useState<string | null>(null);
  const [showForm, setShowForm] = useState(false);
  const [newUsername, setNewUsername] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [creating, setCreating] = useState(false);
  const [createError, setCreateError] = useState<string | null>(null);
  const [validationError, setValidationError] = useState<string | null>(null);

  // Password reset state
  const [resetTarget, setResetTarget] = useState<{ id: string; username: string } | null>(null);
  const [resetPwd, setResetPwd] = useState('');
  const [resetting, setResetting] = useState(false);
  const [resetError, setResetError] = useState<string | null>(null);

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    setValidationError(null);
    setCreateError(null);
    if (!newUsername.trim()) {
      setValidationError(t('usernameRequired'));
      return;
    }
    if (newPassword.length < 6) {
      setValidationError(t('passwordMinLength'));
      return;
    }
    setCreating(true);
    try {
      await apiClient.createUser(newUsername.trim(), newPassword);
      setNewUsername('');
      setNewPassword('');
      setShowForm(false);
      await fetchUsers();
    } catch {
      setCreateError(translate('createUserFailed'));
    } finally {
      setCreating(false);
    }
  };

  const handleDelete = async (id: string, username: string) => {
    if (!window.confirm(tf('deleteUserConfirm', { username }))) return;
    try {
      await apiClient.deleteUser(id);
      await fetchUsers();
    } catch {
      setError(translate('deleteUserFailed'));
    }
  };

  const handleToggleStatus = async (id: string, current: boolean) => {
    try {
      await apiClient.toggleUserStatus(id, !current);
      await fetchUsers();
    } catch {
      setError(translate('toggleUserStatusFailed'));
    }
  };

  const handleResetPassword = async () => {
    if (!resetTarget) return;
    if (resetPwd.length < 6) {
      setResetError(t('passwordMinLength'));
      return;
    }
    setResetting(true);
    setResetError(null);
    try {
      await apiClient.resetUserPassword(resetTarget.id, resetPwd);
      setResetPwd('');
      setResetTarget(null);
    } catch {
      setResetError(translate('resetPasswordFailed'));
    } finally {
      setResetting(false);
    }
  };

  return (
    <div>
      {/* Header + Add button */}
      <div
        style={{
          display: 'flex',
          justifyContent: 'space-between',
          alignItems: 'center',
          marginBottom: '1rem',
        }}
      >
        {(error || failed) && (
          <div style={styles.error}>{error ?? translate('fetchUsersFailed')}</div>
        )}
        <Button
          style={{
            background: '#1d2a4b',
            border: '1px solid #2f4778',
            color: '#f17a8e',
            borderRadius: '8px',
            padding: '0.4rem 0.8rem',
            fontSize: '0.78rem',
            fontWeight: 600,
            cursor: 'pointer',
            marginLeft: 'auto',
          }}
          onClick={() => setShowForm(!showForm)}
        >
          {showForm ? t('cancel') : t('addUser')}
        </Button>
      </div>

      {/* Create user form */}
      {showForm && (
        <div style={styles.card}>
          <form onSubmit={handleCreate}>
            <div
              style={{
                display: 'flex',
                flexDirection: 'column',
                gap: '0.5rem',
                marginBottom: '0.5rem',
              }}
            >
              <input
                style={styles.input}
                placeholder={t('username')}
                value={newUsername}
                onChange={(e) => setNewUsername(e.target.value)}
                autoFocus
              />
              <input
                style={styles.input}
                type="password"
                placeholder={t('password')}
                value={newPassword}
                onChange={(e) => setNewPassword(e.target.value)}
              />
            </div>
            {validationError && <div style={styles.error}>{validationError}</div>}
            {createError && <div style={styles.error}>{createError}</div>}
            <div style={{ display: 'flex', gap: '0.5rem' }}>
              <Button
                type="submit"
                style={{
                  ...styles.submitBtn,
                  opacity: creating ? 0.5 : 1,
                  cursor: creating ? 'not-allowed' : 'pointer',
                }}
                disabled={creating}
              >
                {creating ? '...' : t('create')}
              </Button>
              <Button
                type="button"
                style={styles.cancelBtn}
                onClick={() => {
                  setShowForm(false);
                  setCreateError(null);
                  setValidationError(null);
                  setNewUsername('');
                  setNewPassword('');
                }}
              >
                {t('cancel')}
              </Button>
            </div>
          </form>
        </div>
      )}

      {/* User list */}
      {loading && <p style={{ color: '#666', fontSize: '0.85rem' }}>{t('loadingUsers')}</p>}
      {!loading && users.length === 0 && (
        <p style={{ color: '#666', fontSize: '0.85rem' }}>{t('noUsers')}</p>
      )}
      {users.length > 0 && (
        <div style={{ overflowX: 'auto' }}>
          <table style={styles.table}>
            <thead>
              <tr>
                <th style={styles.th}>{t('username')}</th>
                <th style={styles.th}>{t('role')}</th>
                <th style={styles.th}>{t('status')}</th>
                <th style={styles.th}>{t('createdAt')}</th>
                <th style={styles.th}>{t('actions')}</th>
              </tr>
            </thead>
            <tbody>
              {users.map((u) => (
                <tr key={u.id}>
                  <td style={styles.td}>{u.username}</td>
                  <td style={styles.td}>{u.role}</td>
                  <td style={styles.td}>
                    <span
                      style={{
                        ...styles.badge,
                        ...(u.enabled ? styles.badgeEnabled : styles.badgeDisabled),
                      }}
                    >
                      {u.enabled ? t('enabled') : t('disabled')}
                    </span>
                  </td>
                  <td style={{ ...styles.td, color: '#65719c', fontSize: '0.78rem' }}>
                    {new Date(u.created_at * 1000).toLocaleString()}
                  </td>
                  <td style={styles.td}>
                    <Button
                      style={{ ...styles.actionBtn, ...styles.warnBtn }}
                      onClick={() => setResetTarget({ id: u.id, username: u.username })}
                    >
                      {t('resetPassword')}
                    </Button>
                    <Button
                      style={{ ...styles.actionBtn, ...toggleBtnStyle }}
                      onClick={() => handleToggleStatus(u.id, u.enabled)}
                    >
                      {u.enabled ? t('disable') : t('enable')}
                    </Button>
                    <Button
                      style={{ ...styles.actionBtn, ...styles.deleteBtn }}
                      onClick={() => handleDelete(u.id, u.username)}
                    >
                      {t('delete')}
                    </Button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {/* Password Reset Modal */}
      {resetTarget && (
        <Modal
          label={tf('resetPasswordFor', { username: resetTarget.username })}
          onClose={() => setResetTarget(null)}
          style={styles.modal}
        >
          <h3 style={styles.modalTitle}>
            {tf('resetPasswordFor', { username: resetTarget.username })}
          </h3>
          <input
            style={styles.input}
            type="password"
            placeholder={t('newPasswordLabel')}
            value={resetPwd}
            onChange={(e) => setResetPwd(e.target.value)}
            autoFocus
          />
          {resetError && <div style={{ ...styles.error, marginTop: '0.5rem' }}>{resetError}</div>}
          <div style={{ display: 'flex', gap: '0.5rem', marginTop: '0.75rem' }}>
            <Button
              style={{
                ...styles.submitBtn,
                opacity: resetting ? 0.5 : 1,
                cursor: resetting ? 'not-allowed' : 'pointer',
              }}
              disabled={resetting}
              onClick={handleResetPassword}
            >
              {resetting ? '...' : t('resetPassword')}
            </Button>
            <Button
              style={styles.cancelBtn}
              onClick={() => {
                setResetTarget(null);
                setResetPwd('');
                setResetError(null);
              }}
            >
              {t('cancel')}
            </Button>
          </div>
        </Modal>
      )}
    </div>
  );
}

const toggleBtnStyle: React.CSSProperties = { color: '#f17a8e' };
