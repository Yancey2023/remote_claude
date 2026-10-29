import { getConfig } from '../config';
import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../api/client';
import { queryClient } from '../api/query';
import type { SessionInfo } from '../types/protocol';
import { translate } from '../i18n';
const key = ['sessions'] as const;
const empty: SessionInfo[] = [];
const options = { queryKey: key, queryFn: () => apiClient.listSessions() };
const actions = {
  fetchSessions: async () => {
    try {
      await queryClient.fetchQuery({ ...options, staleTime: 0 });
    } catch {}
  },
  createSession: async (deviceId: string, cwd?: string) => {
    const result = await apiClient.createSession(deviceId, cwd);
    await actions.fetchSessions();
    return state().sessions.find((s) => s.id === result.session_id) ?? null;
  },
  deleteSession: async (id: string) => {
    await apiClient.closeSession(id);
    queryClient.setQueryData<SessionInfo[]>(key, (data) => (data ?? []).filter((s) => s.id !== id));
  },
  addSessionFromWs: (info: { session_id: string; device_id: string; cwd?: string }) => {
    queryClient.setQueryData<SessionInfo[]>(key, (data) => {
      const previous = data ?? [];
      if (previous.some((s) => s.id === info.session_id)) return previous;
      return [
        ...previous,
        {
          id: info.session_id,
          device_id: info.device_id,
          device_name: null,
          user_id: '',
          created_at: Date.now() / 1000,
          cwd: info.cwd ?? null,
        },
      ];
    });
    void queryClient.invalidateQueries({ queryKey: key });
  },
  removeSessionFromWs: (id: string) =>
    queryClient.setQueryData<SessionInfo[]>(key, (data) => (data ?? []).filter((s) => s.id !== id)),
};
function state() {
  const query = queryClient.getQueryState<SessionInfo[]>(key);
  const sessions = query?.data ?? empty;
  return {
    sessions,
    loading: query?.fetchStatus === 'fetching' && !sessions.length,
    error: query?.error ? translate('fetchSessionsFailed') : null,
    ...actions,
  };
}
export const useSessionStore = Object.assign(
  function useSessions<T>(selector: (view: ReturnType<typeof state>) => T): T {
    useQuery(options, queryClient);
    return selector(state());
  },
  {
    getState: state,
    setState: (patch: Partial<ReturnType<typeof state>>) => {
      if (patch.error === null && patch.sessions?.length === 0)
        queryClient.removeQueries({ queryKey: key });
      else if (patch.sessions) queryClient.setQueryData(key, patch.sessions);
      if (patch.loading === false) void queryClient.cancelQueries({ queryKey: key });
    },
  },
);

export function useSessionPolling() {
  useQuery(
    {
      ...options,
      refetchInterval: getConfig().devicePollIntervalMs || 5000,
      refetchIntervalInBackground: false,
    },
    queryClient,
  );
}
