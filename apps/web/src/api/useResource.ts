import { useCallback } from 'react';
import { useQuery } from '@tanstack/react-query';
import { queryClient } from './query';
export function useResource<T>(key: string, fetcher: () => Promise<T[]>) {
  const query = useQuery({ queryKey: [key], queryFn: fetcher }, queryClient);
  const refresh = useCallback(
    () => queryClient.fetchQuery({ queryKey: [key], queryFn: fetcher, staleTime: 0 }),
    [key, fetcher],
  );
  return { data: query.data ?? [], loading: query.isPending, failed: query.isError, refresh };
}
