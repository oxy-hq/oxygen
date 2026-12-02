import { Route, Routes } from "react-router-dom";
import ExperimentDetail from "./ExperimentDetail";
import ExperimentsListPage from "./index";

/** Experiments under `ide/experiments`: pre-registered, priced, run and reported. */
export default function ExperimentRoutes() {
  return (
    <Routes>
      <Route index element={<ExperimentsListPage />} />
      <Route path=':name' element={<ExperimentDetail />} />
    </Routes>
  );
}
