import { getConfig } from '../config';
import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../api/client';
import { queryClient } from '../api/query';
import type { DeviceResponse } from '../types/protocol';
import { translate } from '../i18n';
const key = ['devices'] as const;
const empty: DeviceResponse[] = [];
const options = { queryKey: key, queryFn: () => apiClient.listDevices() };
const actions = {
  fetchDevices: async () => {
    try {
      await queryClient.fetchQuery({ ...options, staleTime: 0 });
    } catch {}
  },
  deleteDevice: async (id: string) => {
    await apiClient.deleteDevice(id);
    queryClient.setQueryData<DeviceResponse[]>(key, (data) =>
      (data ?? []).filter((d) => d.id !== id),
    );
  },
  updateDeviceStatus: (id: string, online: boolean) => {
    queryClient.setQueryData<DeviceResponse[]>(key, (data) =>
      (data ?? []).map((d) => (d.id === id ? { ...d, online } : d)),
    );
  },
};
function state() {
  const query = queryClient.getQueryState<DeviceResponse[]>(key);
  const devices = query?.data ?? empty;
  return {
    devices,
    loading: query?.fetchStatus === 'fetching' && !devices.length,
    error: query?.error ? translate('fetchDevicesFailed') : null,
    ...actions,
  };
}
export const useDeviceStore = Object.assign(
  function useDevices<T>(selector: (view: ReturnType<typeof state>) => T): T {
    useQuery(options, queryClient);
    return selector(state());
  },
  {
    getState: state,
    setState: (patch: Partial<ReturnType<typeof state>>) => {
      if (patch.error === null && patch.devices?.length === 0)
        queryClient.removeQueries({ queryKey: key });
      else if (patch.devices) queryClient.setQueryData(key, patch.devices);
      if (patch.loading === false) void queryClient.cancelQueries({ queryKey: key });
    },
  },
);

export function useDevicePolling() {
  useQuery(
    {
      ...options,
      refetchInterval: getConfig().devicePollIntervalMs || 5000,
      refetchIntervalInBackground: false,
    },
    queryClient,
  );
}
