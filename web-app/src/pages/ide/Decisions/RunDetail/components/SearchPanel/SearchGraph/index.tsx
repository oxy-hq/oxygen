import type { Edge, Node } from "@xyflow/react";
import { useCallback, useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { GRAPH_EDGE_TYPE, GraphCanvas } from "@/pages/ide/components/semanticGraph";
import type { SearchTrace } from "../../../../search";
import { useDecisionRoutes } from "../../../../useDecisionRoutes";
import { buildSearchGraph, type CandidateData } from "./layout";
import { CandidateNode, CheckNode, GroupNode, type HoverState, RoundNode } from "./nodes";

const nodeTypes = {
  "search-candidate": CandidateNode,
  "search-group": GroupNode,
  "search-round": RoundNode,
  "search-check": CheckNode
};

const MIN_HEIGHT = 280;
const MAX_HEIGHT = 820;

/**
 * The search's rounds as a graph: who each round ranked, who went on, and how the pick got
 * to the top. Hovering a candidate lights its path; clicking a stored one opens its page.
 */
export default function SearchGraph({
  runId,
  trace,
  checked,
  pickOrdinal
}: {
  runId: string;
  trace: SearchTrace;
  checked?: number;
  pickOrdinal: number | null;
}) {
  const routes = useDecisionRoutes();
  const navigate = useNavigate();
  const [hovered, setHovered] = useState<number | null>(null);
  const graph = useMemo(
    () => buildSearchGraph(trace, { checked, pickOrdinal }),
    [trace, checked, pickOrdinal]
  );
  const pickId = useMemo(() => {
    for (const n of graph.nodes)
      if (n.type === "search-candidate" && (n.data as CandidateData).pick)
        return (n.data as CandidateData).candidate;
    return null;
  }, [graph]);
  const lit = hovered ?? pickId;
  const nodes: Node[] = useMemo(
    () =>
      graph.nodes.map((n) =>
        n.type === "search-candidate" ? { ...n, data: { ...n.data, lit } satisfies HoverState } : n
      ),
    [graph, lit]
  );
  const edges: Edge[] = useMemo(
    () =>
      graph.edges.map((e) => {
        const on = lit !== null && e.data?.candidate === lit;
        return {
          ...e,
          type: GRAPH_EDGE_TYPE,
          zIndex: on ? 1 : 0,
          style: {
            stroke: on ? "var(--info)" : "var(--border)",
            strokeWidth: on ? 2.5 : 1.5,
            strokeDasharray: e.data?.candidate === undefined ? "4 4" : undefined
          }
        };
      }),
    [graph, lit]
  );
  const onNodeClick = useCallback(
    (_: React.MouseEvent, n: Node) => {
      if (n.type !== "search-candidate") return;
      const ordinal = (n.data as CandidateData).ordinal;
      if (ordinal !== null) navigate(routes.CANDIDATE(runId, ordinal));
    },
    [navigate, routes, runId]
  );
  const height = Math.min(MAX_HEIGHT, Math.max(MIN_HEIGHT, graph.height + 64));
  return (
    <div
      className='overflow-hidden rounded-md border'
      style={{ height }}
      data-testid='decision-search-graph'
    >
      <GraphCanvas
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        onNodeClick={onNodeClick}
        onNodeMouseEnter={(_, n) =>
          setHovered(n.type === "search-candidate" ? (n.data as CandidateData).candidate : null)
        }
        onNodeMouseLeave={() => setHovered(null)}
        onPaneClick={() => setHovered(null)}
        flowKey={`${runId}-${trace.rounds.length}`}
        minZoom={0.2}
      />
    </div>
  );
}
