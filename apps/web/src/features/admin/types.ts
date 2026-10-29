import type { useI18n } from '../../i18n';
export type TabProps = Pick<ReturnType<typeof useI18n>, 't' | 'tf'> & { isMobile: boolean };
