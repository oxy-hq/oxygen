import { FlaskIcon } from "@phosphor-icons/react";
import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { toast } from "sonner";
import { Button } from "@/components/ui/shadcn/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "@/components/ui/shadcn/dialog";
import { Input } from "@/components/ui/shadcn/input";
import { Label } from "@/components/ui/shadcn/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import { useCreateExperiment } from "@/hooks/api/useExperiments";
import { useRole } from "@/hooks/useRole";
import DesignDialog from "@/pages/ide/Experiments/components/DesignDialog";
import { useExperimentRoutes } from "@/pages/ide/Experiments/useExperimentRoutes";
import type { MetricDiff } from "@/types/decision";
import type { DecisionPrediction, ExperimentDesignInput } from "@/types/experiment";
import { formatNumber, formatSigned } from "../../format";
import {
  conversionLine,
  countsOf,
  decisionPrediction,
  prefillFor,
  type RunCounts,
  type Suggestion,
  unitPeriodLabel
} from "../livePrediction";

type Step = "closed" | "convert" | "design";

/** The metric picked, the counts it converts by, and the prediction they make. */
function usePrediction(suggestion: Suggestion, diffs: MetricDiff[]) {
  const { run } = suggestion;
  const [metric, setMetric] = useState(diffs[0]?.metric ?? "");
  const [units, setUnits] = useState("");
  const [periods, setPeriods] = useState("");
  const known = useMemo(() => countsOf(run), [run]);
  const counts: RunCounts = useMemo(
    () => known ?? { units: Number(units), periods: Number(periods) },
    [known, units, periods]
  );
  const diff = diffs.find((d) => d.metric === metric);
  const prediction: DecisionPrediction | null = useMemo(
    () => (diff ? decisionPrediction(suggestion, diff, counts) : null),
    [suggestion, diff, counts]
  );
  return {
    metric,
    setMetric,
    known,
    units,
    setUnits,
    periods,
    setPeriods,
    prediction,
    conversion: diff ? conversionLine(diff, counts) : null,
    per: unitPeriodLabel(counts)
  };
}

type Prediction = ReturnType<typeof usePrediction>;

function MetricSelect({ p, diffs }: { p: Prediction; diffs: MetricDiff[] }) {
  return (
    <div className='flex flex-col gap-1.5'>
      <Label>Metric to test</Label>
      <Select value={p.metric} onValueChange={p.setMetric}>
        <SelectTrigger data-testid='decision-test-live-metric'>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {diffs.map((d) => (
            <SelectItem key={d.metric} value={d.metric}>
              {d.metric} ({formatSigned(d.mean_diff)})
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

function CountField(props: {
  id: string;
  label: string;
  placeholder: string;
  value: string;
  onChange: (v: string) => void;
}) {
  return (
    <div className='flex flex-col gap-1.5'>
      <Label htmlFor={props.id}>{props.label}</Label>
      <Input
        id={props.id}
        inputMode='numeric'
        placeholder={props.placeholder}
        value={props.value}
        onChange={(e) => props.onChange(e.target.value)}
      />
    </div>
  );
}

function CountInputs({ p }: { p: Prediction }) {
  return (
    <div className='grid grid-cols-2 gap-3'>
      <CountField
        id='decision-test-live-units'
        label='Entities the run simulated'
        placeholder='e.g. 40 SKUs'
        value={p.units}
        onChange={p.setUnits}
      />
      <CountField
        id='decision-test-live-periods'
        label="Periods in the run's horizon"
        placeholder='e.g. 28 days'
        value={p.periods}
        onChange={p.setPeriods}
      />
      <p className='col-span-2 text-muted-foreground text-xs'>
        This run does not record them. Both describe the decision's simulation, not the experiment.
      </p>
    </div>
  );
}

function PredictionLine({ prediction, conversion, per }: Prediction) {
  if (!prediction) {
    return (
      <span className='text-muted-foreground'>
        Enter both counts to see the prediction the experiment will test.
      </span>
    );
  }
  const { predicted_low: low, predicted_high: high } = prediction;
  return (
    <>
      {conversion && (
        <div className='mb-1 text-muted-foreground' data-testid='decision-test-live-conversion'>
          {conversion}
        </div>
      )}
      Predicted effect: <strong>{formatSigned(prediction.predicted)}</strong> per {per}
      {low !== undefined && high !== undefined && (
        <span className='text-muted-foreground'>
          {" "}
          [{formatNumber(low)}, {formatNumber(high)}]
        </span>
      )}
      . The report will set the measurement against it.
    </>
  );
}

function ConvertDialog(props: {
  open: boolean;
  setStep: (s: Step) => void;
  p: Prediction;
  diffs: MetricDiff[];
}) {
  const { open, setStep, p, diffs } = props;
  return (
    <Dialog open={open} onOpenChange={(o) => setStep(o ? "convert" : "closed")}>
      <DialogContent data-testid='decision-test-live-dialog'>
        <DialogHeader>
          <DialogTitle>Test this suggestion live</DialogTitle>
          <DialogDescription>
            The run predicts a total over every entity and every period it simulated. An experiment
            measures the effect per {p.known ? p.per : "unit per period"}, so the total is divided
            by both{p.known ? "" : ": say what the run simulated"}.
          </DialogDescription>
        </DialogHeader>
        <div className='flex flex-col gap-3'>
          <MetricSelect p={p} diffs={diffs} />
          {!p.known && <CountInputs p={p} />}
          <div
            className='rounded-md border bg-muted/50 p-3 text-sm'
            data-testid='decision-test-live-prediction'
          >
            <PredictionLine {...p} />
          </div>
        </div>
        <DialogFooter>
          <Button variant='ghost' onClick={() => setStep("closed")}>
            Cancel
          </Button>
          <Button
            disabled={!p.prediction}
            onClick={() => setStep("design")}
            data-testid='decision-test-live-continue'
          >
            Design the experiment
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/**
 * Turns a suggestion into a draft experiment that tests it. The prediction is
 * converted to the experiment's unit (per unit-period) by the entities and
 * horizon the run simulated, and frozen with the design when it registers. A run
 * that cannot say (one read before it reported them) asks for both counts.
 */
export default function TestLiveButton({ run, baseline, best }: Suggestion) {
  const diffs = (best.vs_baseline ?? []).filter((d) => d.mean_diff !== null);
  const suggestion = useMemo(() => ({ run, baseline, best }), [run, baseline, best]);
  const [step, setStep] = useState<Step>("closed");
  const p = usePrediction(suggestion, diffs);
  const create = useCreateExperiment();
  const { is } = useRole();
  const navigate = useNavigate();
  const routes = useExperimentRoutes();

  if (diffs.length === 0 || best.ordinal === null) return null;

  const submit = async (config: ExperimentDesignInput) => {
    await create.mutateAsync(config);
    toast.success(`Created ${config.experiment} as a draft`);
    setStep("closed");
    navigate(routes.DETAIL(config.experiment));
  };

  return (
    <>
      <Button
        size='sm'
        disabled={!is.workspaceEditor}
        title={is.workspaceEditor ? undefined : "Viewers cannot create experiments."}
        onClick={() => setStep("convert")}
        data-testid='decision-test-live'
      >
        <FlaskIcon className='h-4 w-4' />
        Test it live
      </Button>
      <ConvertDialog open={step === "convert"} setStep={setStep} p={p} diffs={diffs} />
      {p.prediction && (
        <DesignDialog
          open={step === "design"}
          onOpenChange={(o) => setStep(o ? "design" : "closed")}
          title='New experiment from a suggestion'
          description='The prediction is frozen with the design at registration. Pricing then says whether the effect is big enough to see.'
          submitLabel='Create experiment'
          prefill={prefillFor(p.prediction, p.per)}
          onSubmit={submit}
        />
      )}
    </>
  );
}
