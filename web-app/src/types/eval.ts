export interface Record {
  cot: string;
  choice: string;
  score: number;
  prompt?: string;
  expected?: string;
  actual_output?: string;
  references?: unknown[];
  duration_ms: number;
  input_tokens: number;
  output_tokens: number;
}

export interface RecallRecord {
  score: number;
  pass: boolean;
  retrieved_contexts: string[];
  reference_contexts: string[];
}

export interface TestResult {
  errors: string[];
  metrics: MetricValue[];
}

export enum MetricKind {
  Similarity = "Similarity",
  Recall = "Recall",
  Correctness = "Correctness"
}

export type SimilarityMetric = {
  type: MetricKind.Similarity;
  score: number;
  records: Record[];
};

export type RecallMetric = {
  type: MetricKind.Recall;
  score: number;
  records: RecallRecord[];
};

type CorrectnessMetric = {
  type: MetricKind.Correctness;
  score: number;
  records: Record[];
};

type MetricValue = SimilarityMetric | RecallMetric | CorrectnessMetric;
