import { useMonitorPods } from "@/hooks/api/airhouse/useAirhouseMonitor";
import type { MonitorPod, PodBody } from "@/services/api/airhouseMonitor";
import { AdminAsync } from "../../components/AdminAsync";
import { formatCount } from "../../utils";
import { MonitorLoading } from "../components/MonitorLoading";
import { MonitorSection } from "../components/MonitorSection";
import { PodRow, PodUnavailable } from "../components/pods/PodRow";
import { SourceNotRead } from "../components/SourceNotRead";
import { sharedQueryMax } from "../podsModel";

const hasBody = (entry: MonitorPod): entry is MonitorPod & { pod: PodBody } => entry.pod !== null;

/** Each data-plane pod: its limits, its numbers and its last hour of queries. */
export const PodsPage = () => {
  const pods = useMonitorPods();
  return (
    <AdminAsync
      query={pods}
      noun='the data planes'
      skeleton={<MonitorLoading id='pods' what='the data planes' rows={4} />}
    >
      {(data) => {
        const notRead = data.sources.pods.state !== "ok";
        if (notRead && data.pools.length === 0) {
          return <SourceNotRead id='pods' what='Data planes' source={data.sources.pods} />;
        }
        const max = sharedQueryMax(data.pools);
        return (
          <>
            {notRead ? (
              <SourceNotRead id='pods' what='Data planes' source={data.sources.pods} />
            ) : null}
            {data.pools.some((pool) => pool.pods.some(hasBody)) ? (
              <p
                className='text-muted-foreground text-xs'
                data-testid='admin-airhouse-monitor-pods-scale'
              >
                The charts share one scale: up to {formatCount(max)} queries a minute.
              </p>
            ) : null}
            {data.pools.map((pool) => (
              <MonitorSection
                key={pool.name}
                id={`pool-${pool.name}`}
                title={pool.name}
                trailing={<span className='font-mono'>{pool.host}</span>}
              >
                <div className='space-y-2'>
                  {pool.error ? (
                    <PodUnavailable
                      id={`pool-${pool.name}-error`}
                      name={pool.host}
                      error={pool.error}
                    />
                  ) : null}
                  {!pool.error && pool.pods.length === 0 ? (
                    <p className='text-muted-foreground text-xs'>No pod found in this pool.</p>
                  ) : null}
                  {pool.pods.map((entry) =>
                    hasBody(entry) ? (
                      <PodRow key={entry.address} entry={entry} max={max} />
                    ) : (
                      <PodUnavailable
                        key={entry.address}
                        id={entry.address}
                        name={entry.address}
                        error={entry.error ?? "No answer."}
                      />
                    )
                  )}
                </div>
              </MonitorSection>
            ))}
          </>
        );
      }}
    </AdminAsync>
  );
};
