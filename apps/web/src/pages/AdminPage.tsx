import { useState } from 'react';
import { useI18n } from '../i18n';
import { useIsMobile } from '../hooks/useIsMobile';
import { UsersTab } from '../features/admin/UsersTab';
import { DevicesTab } from '../features/admin/DevicesTab';
import { SessionsTab } from '../features/admin/SessionsTab';
import { TabBar, type Tab } from '../features/admin/TabBar';
import { styles } from '../features/admin/styles';

export function AdminPage() {
  const { t, tf } = useI18n();
  const isMobile = useIsMobile(900);
  const [activeTab, setActiveTab] = useState<Tab>('users');

  return (
    <div style={styles.container(isMobile)}>
      <h2 style={styles.title}>{t('admin')}</h2>
      <TabBar activeTab={activeTab} onSelect={setActiveTab} t={t} isMobile={isMobile} />
      {activeTab === 'users' && <UsersTab t={t} tf={tf} isMobile={isMobile} />}
      {activeTab === 'devices' && <DevicesTab t={t} tf={tf} isMobile={isMobile} />}
      {activeTab === 'sessions' && <SessionsTab t={t} tf={tf} isMobile={isMobile} />}
    </div>
  );
}
