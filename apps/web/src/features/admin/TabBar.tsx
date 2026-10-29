import type { TabProps } from './types';
export type Tab = 'users' | 'devices' | 'sessions';
export function TabBar({
  activeTab,
  onSelect,
  t,
  isMobile,
}: {
  activeTab: Tab;
  onSelect: (t: Tab) => void;
  t: TabProps['t'];
  isMobile: boolean;
}) {
  const tabs: { key: Tab; label: string }[] = [
    { key: 'users', label: t('adminUsers') },
    { key: 'devices', label: t('adminDevices') },
    { key: 'sessions', label: t('adminSessions') },
  ];
  return (
    <div style={tabBarStyles.container}>
      {tabs.map((tab) => (
        <button
          key={tab.key}
          onClick={() => onSelect(tab.key)}
          style={{
            ...tabBarStyles.tab,
            ...(activeTab === tab.key ? tabBarStyles.active : {}),
            padding: isMobile ? '0.4rem 0.9rem' : '0.5rem 1.2rem',
          }}
        >
          {tab.label}
        </button>
      ))}
    </div>
  );
}

const tabBarStyles: Record<string, React.CSSProperties> = {
  container: {
    display: 'flex',
    gap: '0.25rem',
    marginBottom: '1rem',
    borderBottom: '1px solid #1d2b50',
    paddingBottom: 0,
  },
  tab: {
    background: 'none',
    border: 'none',
    borderBottom: '2px solid transparent',
    color: '#727ea6',
    fontSize: '0.85rem',
    fontWeight: 600,
    cursor: 'pointer',
    transition: 'color 0.15s, border-color 0.15s',
  },
  active: {
    color: '#f17a8e',
    borderBottom: '2px solid #f17a8e',
  },
};
