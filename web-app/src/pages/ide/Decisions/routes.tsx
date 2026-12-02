import { Route, Routes } from "react-router-dom";
import CandidateDetail from "./CandidateDetail";
import DecisionsPage from "./index";
import RunDetail from "./RunDetail";

/** Decision-engine runs under `ide/decisions` (evaluate, optimize, backtest): the list, a run, one candidate. */
export default function DecisionRoutes() {
  return (
    <Routes>
      <Route index element={<DecisionsPage />} />
      <Route path='runs/:runId' element={<RunDetail />} />
      <Route path='runs/:runId/candidates/:ordinal' element={<CandidateDetail />} />
    </Routes>
  );
}
