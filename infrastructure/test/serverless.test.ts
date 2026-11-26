import * as path from 'node:path';
import { App, Duration, Stack, aws_ec2 as ec2, aws_lambda as lambda, aws_s3 as s3, Aspects } from 'aws-cdk-lib';
import { Annotations, Match, Template } from 'aws-cdk-lib/assertions';
import { describe, expect, it } from 'vitest';
import { ALLOWED_RESOURCE_TYPES, ServerlessGuard } from '../lib/serverless-guard.js';
import { StrandlingsStack, Stage } from '../lib/strandlings-stack.js';

const synth = (stage: Stage = 'demo', extra: Record<string, unknown> = {}) => {
  const app = new App();
  const stack = new StrandlingsStack(app, 'T', {
    stage,
    env: { account: '123456789012', region: 'us-east-2' },
    // Hermetic: never pick up a real build from target/lambda.
    rustBuildDir: path.resolve(import.meta.dirname, 'no-such-build-dir'),
    stubLambdas: true,
    alertEmail: 'ops@example.com',
    monthlyBudgetUsd: 25,
    ...extra,
  });
  return { stack, template: Template.fromStack(stack) };
};

const types = (t: Template) => Object.values(t.toJSON().Resources as Record<string, { Type: string }>).map((r) => r.Type);
const resourcesOf = (t: Template, type: string) => Object.values(t.findResources(type)) as Array<{ Properties: Record<string, any>; DeletionPolicy?: string }>;

describe('the AWS deployment is serverless only', () => {
  const { stack, template } = synth();

  it('contains only allow-listed, fully managed resource types', () => {
    const unexpected = [...new Set(types(template))].filter((t) => !ALLOWED_RESOURCE_TYPES.has(t));
    expect(unexpected).toEqual([]);
  });

  it('has no server, container, cluster, network or website-hosting resources', () => {
    const forbidden = ['AWS::EC2::', 'AWS::ECS::', 'AWS::EKS::', 'AWS::RDS::', 'AWS::ElastiCache::', 'AWS::OpenSearchService::', 'AWS::ElasticLoadBalancing', 'AWS::MSK::', 'AWS::Kinesis::', 'AWS::S3::', 'AWS::CloudFront::', 'AWS::AutoScaling::', 'Custom::'];
    for (const t of types(template)) for (const f of forbidden) expect(t.startsWith(f), `${t} must not be deployed`).toBe(false);
  });

  it('synthesizes without errors from the guard (stub warnings are allowed)', () => {
    expect(Annotations.fromStack(stack).findError('*', Match.anyValue())).toEqual([]);
  });

  it('runs every function as Rust on arm64 outside any VPC, with bounded size and time', () => {
    const fns = resourcesOf(template, 'AWS::Lambda::Function');
    expect(fns.map((f) => f.Properties.FunctionName).sort()).toEqual(['strandlings-demo-agent', 'strandlings-demo-api', 'strandlings-demo-stream', 'strandlings-demo-tick']);
    for (const f of fns) {
      expect(f.Properties.Runtime).toBe('provided.al2023');
      expect(f.Properties.Architectures).toEqual(['arm64']);
      expect(f.Properties.VpcConfig).toBeUndefined();
      expect(f.Properties.ReservedConcurrentExecutions).toBeUndefined();
      expect(f.Properties.Timeout).toBeLessThanOrEqual(60);
      expect(f.Properties.MemorySize).toBeLessThanOrEqual(1024);
      expect(f.Properties.TracingConfig).toEqual({ Mode: 'Active' });
    }
  });

  it('has no Lambda function URLs (API Gateway HTTP API is the front door)', () => {
    expect(types(template)).not.toContain('AWS::Lambda::Url');
    template.resourceCountIs('AWS::ApiGatewayV2::Api', 1);
  });

  it('keeps all state in one on-demand DynamoDB table with PITR, TTL and a stream', () => {
    template.resourceCountIs('AWS::DynamoDB::Table', 1);
    template.hasResourceProperties('AWS::DynamoDB::Table', {
      BillingMode: 'PAY_PER_REQUEST',
      PointInTimeRecoverySpecification: { PointInTimeRecoveryEnabled: true },
      TimeToLiveSpecification: { AttributeName: 'ttl', Enabled: true },
      StreamSpecification: { StreamViewType: 'NEW_IMAGE' },
      SSESpecification: Match.anyValue(),
    });
  });

  it('bounds model concurrency with the SQS event source, not reserved concurrency', () => {
    const maps = resourcesOf(template, 'AWS::Lambda::EventSourceMapping').filter((m) => JSON.stringify(m.Properties.EventSourceArn).includes('AgentQueue'));
    expect(maps).toHaveLength(1);
    const max = maps[0].Properties.ScalingConfig.MaximumConcurrency;
    expect(max).toBeGreaterThanOrEqual(2);
    expect(max).toBeLessThanOrEqual(10);
    expect(maps[0].Properties.BatchSize).toBe(1);
  });

  it('gives the queues a dead-letter queue, encryption and a visibility timeout of at least 6x the consumer timeout', () => {
    const queues = resourcesOf(template, 'AWS::SQS::Queue');
    expect(queues).toHaveLength(3);
    const main = queues.find((q) => q.Properties.QueueName === 'strandlings-demo-agent-turns')!;
    expect(main.Properties.VisibilityTimeout).toBeGreaterThanOrEqual(6 * 60);
    expect(main.Properties.RedrivePolicy.maxReceiveCount).toBe(2);
    expect(main.Properties.SqsManagedSseEnabled).toBe(true);
  });

  it('drives cloud decisions from EventBridge Scheduler and can switch them off', () => {
    template.hasResourceProperties('AWS::Scheduler::Schedule', { ScheduleExpression: 'rate(1 minute)', FlexibleTimeWindow: { Mode: 'OFF' }, State: 'ENABLED' });
    const dev = synth('dev').template;
    dev.hasResourceProperties('AWS::Scheduler::Schedule', { State: 'DISABLED' });
    synth('demo', { cloudDecisionsEnabled: false }).template.hasResourceProperties('AWS::Scheduler::Schedule', { State: 'DISABLED' });
  });

  it('throttles the public API and logs every request', () => {
    template.hasResourceProperties('AWS::ApiGatewayV2::Stage', {
      DefaultRouteSettings: { ThrottlingRateLimit: 50, ThrottlingBurstLimit: 100, DetailedMetricsEnabled: true },
      AccessLogSettings: Match.objectLike({ DestinationArn: Match.anyValue() }),
    });
  });

  it('serves the web app from Amplify Hosting and nothing else hosts a site', () => {
    template.resourceCountIs('AWS::Amplify::App', 1);
    expect(types(template).filter((t) => t.startsWith('AWS::S3::') || t.startsWith('AWS::CloudFront::'))).toEqual([]);
  });

  it('lets only IAM publish to the dashboard channel and only an API key subscribe', () => {
    template.hasResourceProperties('AWS::AppSync::Api', {
      EventConfig: Match.objectLike({
        DefaultPublishAuthModes: [{ AuthType: 'AWS_IAM' }],
        DefaultSubscribeAuthModes: [{ AuthType: 'API_KEY' }],
      }),
    });
    template.hasResourceProperties('AWS::AppSync::ChannelNamespace', { Name: 'dashboard' });
  });

  it('grants least-privilege IAM: no wildcard actions, wildcard resources only where AWS requires them (X-Ray, ListStreams)', () => {
    for (const p of resourcesOf(template, 'AWS::IAM::Policy')) {
      for (const st of p.Properties.PolicyDocument.Statement as Array<{ Action: string | string[]; Resource: unknown; Effect: string }>) {
        const actions = ([] as string[]).concat(st.Action);
        for (const a of actions) {
          expect(a === '*' || a.endsWith(':*') && !a.startsWith('xray'), `action ${a} is too broad`).toBe(false);
        }
        if (st.Resource === '*') expect(actions.every((a) => a.startsWith('xray:') || a === 'dynamodb:ListStreams'), `Resource * only for actions that cannot be scoped, got ${actions}`).toBe(true);
      }
    }
  });

  it('restricts Bedrock to the configured Nova profile and its foundation model', () => {
    const statements = resourcesOf(template, 'AWS::IAM::Policy').flatMap((p) => p.Properties.PolicyDocument.Statement as any[]);
    const bedrock = statements.filter((s) => ([] as string[]).concat(s.Action).some((a) => a.startsWith('bedrock:')));
    expect(bedrock).toHaveLength(2); /* api + agent, same scope */
    expect(JSON.stringify(bedrock[0].Resource)).toContain('inference-profile/us.amazon.nova-lite-v1:0');
    expect(JSON.stringify(bedrock[0].Resource)).toContain('foundation-model/amazon.nova-lite-v1:0');
    expect(JSON.stringify(bedrock[0].Resource)).not.toMatch(/"\*"/);
  });

  it('gives only the agent and api functions Bedrock access and only the stream function AppSync publish rights', () => {
    const json = JSON.stringify(template.toJSON());
    expect((json.match(/bedrock:InvokeModel/g) ?? []).length).toBeGreaterThan(0);
    const policies = resourcesOf(template, 'AWS::IAM::Policy');
    const withBedrock = policies.filter((p) => JSON.stringify(p).includes('bedrock:'));
    const bedrockRoles = withBedrock.map((p) => JSON.stringify(p.Properties.Roles)).sort();
    expect(bedrockRoles).toHaveLength(2);
    expect(bedrockRoles.some((r) => r.includes('agent'))).toBe(true);
    expect(bedrockRoles.some((r) => r.includes('api'))).toBe(true);
    expect(bedrockRoles.some((r) => r.includes('tick') || r.includes('stream'))).toBe(false);
    const withPublish = policies.filter((p) => JSON.stringify(p).includes('appsync:EventPublish'));
    expect(withPublish.map((p) => JSON.stringify(p.Properties.Roles))).toEqual([expect.stringContaining('stream')]);
  });

  it('sets log retention on every function and the API (no unbounded logs, no custom resource)', () => {
    const groups = resourcesOf(template, 'AWS::Logs::LogGroup');
    expect(groups.length).toBeGreaterThanOrEqual(5);
    for (const g of groups) expect(g.Properties.RetentionInDays).toBe(14);
  });

  it('alarms on errors, dead letters and API 5xx, and publishes a dashboard', () => {
    expect(resourcesOf(template, 'AWS::CloudWatch::Alarm').length).toBeGreaterThanOrEqual(7);
    template.resourceCountIs('AWS::CloudWatch::Dashboard', 1);
  });

  it('keeps the API Lambda under the API Gateway limit and gives the badge routes enough memory', () => {
    const api = resourcesOf(template, 'AWS::Lambda::Function').find((f) => f.Properties.FunctionName === 'strandlings-demo-api')!;
    expect(api.Properties.Timeout).toBeLessThan(30);
    expect(api.Properties.MemorySize).toBe(1024);
    expect(api.Properties.Environment.Variables.MODEL_TIMEOUT_S).toBe('8');
  });

  it('serves the public passport page for /p/<id> from Amplify and exposes the card hash header through CORS', () => {
    template.hasResourceProperties('AWS::Amplify::App', { CustomRules: [{ Source: '/p/<*>', Target: '/passport.html', Status: '200' }] });
    template.hasResourceProperties('AWS::ApiGatewayV2::Api', { CorsConfiguration: Match.objectLike({ ExposeHeaders: ['x-card-sha256'] }) });
  });

  it('sends the same security headers from Amplify as the local server: scripts only from the app itself', () => {
    const app = resourcesOf(template, 'AWS::Amplify::App')[0];
    const headers = String(app.Properties.CustomHeaders);
    expect(headers).toContain("script-src 'self'");
    expect(headers).toContain("frame-ancestors 'none'");
    expect(headers).toContain('X-Content-Type-Options');
  });

  it('forwards only inserted EVENT# rows from the stream', () => {
    const maps = resourcesOf(template, 'AWS::Lambda::EventSourceMapping').filter((m) => m.Properties.FilterCriteria);
    expect(JSON.stringify(maps[0].Properties.FilterCriteria)).toContain('INSERT');
    expect(JSON.stringify(maps[0].Properties.FilterCriteria)).toContain('EVENT#');
  });

  it('lets only the API function read the two SSM parameters', () => {
    const withSsm = resourcesOf(template, 'AWS::IAM::Policy').filter((p) => JSON.stringify(p.Properties.PolicyDocument).includes('ssm:GetParameter'));
    expect(withSsm).toHaveLength(1);
    expect(JSON.stringify(withSsm[0].Properties.Roles)).toContain('api');
    expect(JSON.stringify(withSsm[0].Properties.PolicyDocument)).toContain('public-secret');
  });

  it('creates a spend notification (not a limit) only when asked', () => {
    template.resourceCountIs('AWS::Budgets::Budget', 1);
    expect(types(synth('demo', { alertEmail: undefined, monthlyBudgetUsd: undefined }).template)).not.toContain('AWS::Budgets::Budget');
  });

  it('tears down cleanly outside production and retains data in production', () => {
    const demoTable = resourcesOf(template, 'AWS::DynamoDB::Table')[0];
    expect(demoTable.DeletionPolicy).toBe('Delete');
    const prodTable = resourcesOf(synth('prod').template, 'AWS::DynamoDB::Table')[0];
    expect(prodTable.DeletionPolicy).toBe('Retain');
  });

  it('never puts the presenter token or any secret in the template', () => {
    const json = JSON.stringify(template.toJSON());
    expect(json).toContain('/strandlings/demo/presenter-token-sha256');
    expect(json).not.toMatch(/AKIA[0-9A-Z]{16}/);
    expect(json.toLowerCase()).not.toContain('secretaccesskey');
  });

  it('refuses to synthesize placeholder Lambdas unless explicitly allowed', () => {
    expect(() => synth('demo', { stubLambdas: false })).toThrow(/Missing .*bootstrap/);
  });
});

describe('the guard stops a non-serverless change at synth time', () => {
  const run = (build: (s: Stack) => void) => {
    const app = new App();
    const stack = new Stack(app, 'X', { env: { account: '123456789012', region: 'us-east-2' } });
    build(stack);
    Aspects.of(stack).add(new ServerlessGuard());
    app.synth();
    return Annotations.fromStack(stack).findError('*', Match.anyValue()).map((e) => String(e.entry.data));
  };

  it('rejects a VPC with NAT gateways', () => {
    const errors = run((s) => { new ec2.Vpc(s, 'Vpc'); });
    expect(errors.join('\n')).toMatch(/AWS::EC2::.*not allowed/);
  });

  it('rejects an S3 bucket', () => {
    expect(run((s) => { new s3.Bucket(s, 'B'); }).join('\n')).toMatch(/AWS::S3::Bucket is not allowed/);
  });

  it('rejects a Lambda with reserved concurrency, on x86, on another runtime or with a long timeout', () => {
    const errors = run((s) => {
      new lambda.Function(s, 'F', {
        runtime: lambda.Runtime.NODEJS_22_X,
        handler: 'index.handler',
        code: lambda.Code.fromInline('exports.handler = async () => ({})'),
        reservedConcurrentExecutions: 3,
        timeout: Duration.seconds(300),
      });
    });
    const text = errors.join('\n');
    expect(text).toMatch(/provided\.al2023/);
    expect(text).toMatch(/arm64/);
    expect(text).toMatch(/reserved concurrency/);
    expect(text).toMatch(/exceeds 60s/);
  });
});
