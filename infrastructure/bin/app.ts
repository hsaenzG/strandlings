import * as path from 'node:path';
import { App } from 'aws-cdk-lib';
import { StrandlingsStack, Stage } from '../lib/strandlings-stack.js';

const app = new App();
const stage = (app.node.tryGetContext('stage') ?? 'demo') as Stage;
if (!['dev', 'demo', 'prod'].includes(stage)) throw new Error(`stage must be dev, demo or prod, got ${stage}`);
const num = (k: string): number | undefined => (app.node.tryGetContext(k) === undefined ? undefined : Number(app.node.tryGetContext(k)));

new StrandlingsStack(app, `Strandlings-${stage}`, {
  stage,
  // Region comes from your CLI configuration. Nothing is deployed by `cdk synth`.
  env: { account: process.env.CDK_DEFAULT_ACCOUNT, region: process.env.CDK_DEFAULT_REGION },
  rustBuildDir: path.resolve(import.meta.dirname, '../../target/lambda'),
  stubLambdas: app.node.tryGetContext('stubLambdas') === 'true' || app.node.tryGetContext('stubLambdas') === true,
  modelId: app.node.tryGetContext('modelId'),
  maxInferencesPerDevicePerHour: num('maxInferencesPerDevicePerHour'),
  maxInferencesGlobalPerMinute: num('maxInferencesGlobalPerMinute'),
  agentMaxConcurrency: num('agentMaxConcurrency'),
  apiRateLimit: num('apiRateLimit'),
  apiBurstLimit: num('apiBurstLimit'),
  cloudDecisionsEnabled: app.node.tryGetContext('cloudDecisions') === undefined ? undefined : String(app.node.tryGetContext('cloudDecisions')) === 'true',
  alertEmail: app.node.tryGetContext('alertEmail'),
  monthlyBudgetUsd: num('monthlyBudgetUsd'),
  locale: app.node.tryGetContext('locale'),
  agentCore: app.node.tryGetContext('agentCore') === undefined ? undefined : String(app.node.tryGetContext('agentCore')) !== 'false',
});
