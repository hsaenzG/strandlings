import * as path from 'node:path';
import * as fs from 'node:fs';
import {
  Annotations, Aspects, CfnOutput, Duration, Expiration, RemovalPolicy, Stack, StackProps, Tags,
  aws_amplify as amplify,
  aws_apigatewayv2 as apigw,
  aws_apigatewayv2_integrations as integrations,
  aws_bedrockagentcore as agentcore,
  aws_ecr_assets as ecrAssets,
  aws_appsync as appsync,
  aws_budgets as budgets,
  aws_cloudwatch as cw,
  aws_cloudwatch_actions as cwActions,
  aws_dynamodb as ddb,
  aws_iam as iam,
  aws_lambda as lambda,
  aws_lambda_event_sources as sources,
  aws_logs as logs,
  aws_scheduler as scheduler,
  aws_sns as sns,
  aws_sns_subscriptions as subs,
  aws_sqs as sqs,
  aws_ssm as ssm,
} from 'aws-cdk-lib';
import { Construct } from 'constructs';
import { ServerlessGuard } from './serverless-guard.js';

export type Stage = 'dev' | 'demo' | 'prod';

export interface StrandlingsProps extends StackProps {
  stage: Stage;
  /** Directory with one sub-directory per function holding the `bootstrap` binary (cargo lambda build output). */
  rustBuildDir: string;
  /** Allow placeholder code so synth and tests work before the Rust Lambdas exist. Never for a real deploy. */
  stubLambdas?: boolean;
  /** Bedrock inference profile id used by the creatures. */
  modelId?: string;
  maxInferencesPerDevicePerHour?: number;
  maxInferencesGlobalPerMinute?: number;
  /** Hard bound on concurrent model turns (SQS event source maximum concurrency, min 2). */
  agentMaxConcurrency?: number;
  apiRateLimit?: number;
  apiBurstLimit?: number;
  /** Start with the cloud-decision schedule disabled (cost safety). The presenter can also switch it off at runtime. */
  cloudDecisionsEnabled?: boolean;
  alertEmail?: string;
  monthlyBudgetUsd?: number;
  /** Greeting and quest language: en, ja or es. */
  locale?: string;
  /**
   * Run the agent turn in Amazon Bedrock AgentCore Runtime (one microVM session per creature). Default true.
   * False keeps the turn inside the agent Lambda, which is the rollback path.
   */
  agentCore?: boolean;
}

const FUNCTIONS = ['strandlings-api', 'strandlings-agent', 'strandlings-tick', 'strandlings-stream'] as const;
type FnName = (typeof FUNCTIONS)[number];

export class StrandlingsStack extends Stack {
  readonly table: ddb.Table;
  readonly eventsApi: appsync.EventApi;
  readonly httpApi: apigw.HttpApi;

  constructor(scope: Construct, id: string, props: StrandlingsProps) {
    super(scope, id, props);
    const stage = props.stage;
    const name = (s: string) => `strandlings-${stage}-${s}`;
    const ephemeral = stage !== 'prod';
    const removal = ephemeral ? RemovalPolicy.DESTROY : RemovalPolicy.RETAIN;
    const maxPerDevice = props.maxInferencesPerDevicePerHour ?? 12;
    const maxGlobal = props.maxInferencesGlobalPerMinute ?? 20;
    const agentConcurrency = Math.max(2, props.agentMaxConcurrency ?? 5);
    const modelId = props.modelId ?? 'us.amazon.nova-lite-v1:0';

    Aspects.of(this).add(new ServerlessGuard());
    Tags.of(this).add('Project', 'strandlings');
    Tags.of(this).add('Stage', stage);
    Tags.of(this).add('ManagedBy', 'cdk');

    // ---------------------------------------------------------------- state: one on-demand table
    // Item families (docs/deployment.md): CREATURE#id, SERIAL#GEN-0001 (uniqueness), LEDGER#key (idempotency),
    // QUEST#id, EXCHANGE#id, PUBLIC#pid (consent), EVENT#hour (TTL), AUDIT#day, CONFIG, INFER#agent#hour (caps).
    this.table = new ddb.Table(this, 'Table', {
      tableName: name('state'),
      partitionKey: { name: 'pk', type: ddb.AttributeType.STRING },
      sortKey: { name: 'sk', type: ddb.AttributeType.STRING },
      billingMode: ddb.BillingMode.PAY_PER_REQUEST,
      pointInTimeRecoverySpecification: { pointInTimeRecoveryEnabled: true },
      stream: ddb.StreamViewType.NEW_IMAGE,
      timeToLiveAttribute: 'ttl',
      encryption: ddb.TableEncryption.AWS_MANAGED,
      removalPolicy: removal,
    });
    // gsi1: public id -> creature, and "creatures whose next cloud decision is due".
    this.table.addGlobalSecondaryIndex({
      indexName: 'gsi1',
      partitionKey: { name: 'gsi1pk', type: ddb.AttributeType.STRING },
      sortKey: { name: 'gsi1sk', type: ddb.AttributeType.STRING },
      projectionType: ddb.ProjectionType.ALL,
    });

    // The presenter token hash lives in SSM Parameter Store. It is created out of band so it never appears in a template:
    //   aws ssm put-parameter --name /strandlings/<stage>/presenter-token-sha256 --type SecureString --value <sha256 hex>
    const presenterParamName = `/strandlings/${stage}/presenter-token-sha256`;
    const presenterParam = ssm.StringParameter.fromSecureStringParameterAttributes(this, 'PresenterParam', { parameterName: presenterParamName });
    // HMAC key for public passport ids, also created out of band (random 32 bytes).
    const publicSecretName = `/strandlings/${stage}/public-secret`;
    const publicSecretParam = ssm.StringParameter.fromSecureStringParameterAttributes(this, 'PublicSecretParam', { parameterName: publicSecretName });

    // ---------------------------------------------------------------- queue that bounds model turns
    const agentDlq = new sqs.Queue(this, 'AgentDlq', {
      queueName: name('agent-turns-dlq'),
      retentionPeriod: Duration.days(4),
      encryption: sqs.QueueEncryption.SQS_MANAGED,
      enforceSSL: true,
      removalPolicy: removal,
    });
    const agentQueue = new sqs.Queue(this, 'AgentQueue', {
      queueName: name('agent-turns'),
      // Visibility timeout must be at least 6x the consumer timeout (60 s).
      visibilityTimeout: Duration.seconds(360),
      // A stale ambient decision is worthless: let it expire instead of piling up.
      retentionPeriod: Duration.hours(1),
      encryption: sqs.QueueEncryption.SQS_MANAGED,
      enforceSSL: true,
      deadLetterQueue: { queue: agentDlq, maxReceiveCount: 2 },
      removalPolicy: removal,
    });
    const streamDlq = new sqs.Queue(this, 'StreamDlq', {
      queueName: name('stream-dlq'),
      retentionPeriod: Duration.days(4),
      encryption: sqs.QueueEncryption.SQS_MANAGED,
      enforceSSL: true,
      removalPolicy: removal,
    });

    // ---------------------------------------------------------------- realtime: AppSync Events (managed WebSocket pub/sub)
    // Publishing is IAM only (the stream Lambda). Subscribing uses an API key so the read-only stage dashboard needs no login.
    // Everything published is already public-safe (no tokens, no private memories).
    this.eventsApi = new appsync.EventApi(this, 'Events', {
      apiName: name('events'),
      authorizationConfig: {
        authProviders: [
          { authorizationType: appsync.AppSyncAuthorizationType.IAM },
          { authorizationType: appsync.AppSyncAuthorizationType.API_KEY, apiKeyConfig: { name: 'dashboard-subscribe', expires: Expiration.after(Duration.days(30)) } },
        ],
        connectionAuthModeTypes: [appsync.AppSyncAuthorizationType.API_KEY, appsync.AppSyncAuthorizationType.IAM],
        defaultPublishAuthModeTypes: [appsync.AppSyncAuthorizationType.IAM],
        defaultSubscribeAuthModeTypes: [appsync.AppSyncAuthorizationType.API_KEY],
      },
    });
    this.eventsApi.addChannelNamespace('dashboard');

    // ---------------------------------------------------------------- static web app: Amplify Hosting (not S3 + CloudFront)
    // /p/<id> is the public passport: one static page that reads the id from the URL.
    // Same security headers the local server sends. Scripts only from the app itself; data only from the API and AppSync.
    const csp = `default-src 'self'; img-src 'self' data: blob: https://*.execute-api.${this.region}.amazonaws.com; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self' https://*.execute-api.${this.region}.amazonaws.com https://*.amazonaws.com wss://*.amazonaws.com; frame-ancestors 'none'`;
    const customHeaders = [
      'customHeaders:',
      "  - pattern: '**'",
      '    headers:',
      `      - key: Content-Security-Policy`,
      `        value: "${csp}"`,
      '      - key: X-Content-Type-Options',
      '        value: nosniff',
      '      - key: X-Frame-Options',
      '        value: DENY',
      '      - key: Referrer-Policy',
      '        value: no-referrer',
    ].join('\n');
    const web = new amplify.CfnApp(this, 'Web', { name: name('web'), platform: 'WEB', customHeaders, customRules: [{ source: '/p/<*>', target: '/passport.html', status: '200' }] });
    new amplify.CfnBranch(this, 'WebMain', { appId: web.attrAppId, branchName: 'main', stage: stage === 'prod' ? 'PRODUCTION' : 'DEVELOPMENT', enableAutoBuild: false });
    const webOrigin = `https://main.${web.attrDefaultDomain}`;

    // Bedrock: the inference profile in this account plus the foundation models it routes to.
    const baseModel = modelId.replace(/^(us|eu|apac|global)\./, '');
    const bedrockInvoke = () => new iam.PolicyStatement({
      actions: ['bedrock:InvokeModel', 'bedrock:InvokeModelWithResponseStream'],
      resources: [
        this.formatArn({ service: 'bedrock', resource: 'inference-profile', resourceName: modelId, account: this.account, region: this.region }),
        `arn:${this.partition}:bedrock:*::foundation-model/${baseModel}`,
      ],
    });

    // ---------------------------------------------------------------- AgentCore Runtime: one creature, one session
    // The agent turn runs in a container on Amazon Bedrock AgentCore Runtime. Each `runtimeSessionId` (a creature) gets its
    // own isolated microVM, billed only while it works and released after 15 idle minutes: it still scales to zero.
    // The microVM is only a place to run and a warm cache; every fact about a creature stays in DynamoDB.
    const useAgentCore = props.agentCore ?? true;
    const creatureRuntime = useAgentCore
      ? new agentcore.Runtime(this, 'CreatureRuntime', {
          runtimeName: `strandlings_${stage}_creature`,
          description: 'One Strands Harness turn for one creature. One creature, one session, one microVM.',
          agentRuntimeArtifact: agentcore.AgentRuntimeArtifact.fromAsset(path.resolve(import.meta.dirname, '../runtime-image'), { platform: ecrAssets.Platform.LINUX_ARM64 }),
          protocolConfiguration: agentcore.ProtocolType.HTTP,
          lifecycleConfiguration: { idleRuntimeSessionTimeout: Duration.minutes(15), maxLifetime: Duration.hours(1) },
          environmentVariables: {
            RUST_LOG: 'info,strands=warn',
            STAGE: stage,
            TABLE_NAME: this.table.tableName,
            MODEL_ID: modelId,
            MAX_INFERENCES_PER_DEVICE_PER_HOUR: String(maxPerDevice),
            MAX_INFERENCES_GLOBAL_PER_MINUTE: String(maxGlobal),
            STRANDLINGS_DEMO_MODE: stage === 'prod' ? '0' : '1',
            DISPLAY_LOCALE: props.locale ?? 'en',
            BRAIN: 'strands',
            HARNESS_SESSIONS: 'off',
            MODEL_TIMEOUT_S: '25',
          },
        })
      : undefined;
    if (creatureRuntime) {
      this.table.grantReadWriteData(creatureRuntime.role);
      creatureRuntime.addToRolePolicy(bedrockInvoke());
    }

    // ---------------------------------------------------------------- functions (Rust, arm64, no VPC)
    const code = (fn: FnName): lambda.Code => {
      const dir = path.resolve(props.rustBuildDir, fn);
      if (fs.existsSync(path.join(dir, 'bootstrap'))) return lambda.Code.fromAsset(dir);
      if (props.stubLambdas) {
        Annotations.of(this).addWarningV2('strandlings:stub-lambda', `${fn}: using placeholder code. Build with \`cargo lambda build --release --arm64\` before deploying.`);
        return lambda.Code.fromAsset(path.resolve(import.meta.dirname, '../lambda-stub'));
      }
      throw new Error(`Missing ${dir}/bootstrap. Build the Rust Lambdas first (cargo lambda build --release --arm64 --output-dir target/lambda) or pass -c stubLambdas=true for synth only.`);
    };
    const logGroup = (fn: FnName) => new logs.LogGroup(this, `${fn}-logs`, {
      logGroupName: `/aws/lambda/${name(fn.replace('strandlings-', ''))}`,
      retention: logs.RetentionDays.TWO_WEEKS,
      removalPolicy: RemovalPolicy.DESTROY,
    });
    const makeFn = (fn: FnName, o: { memory: number; timeout: number; description: string; env?: Record<string, string> }) =>
      new lambda.Function(this, fn, {
        functionName: name(fn.replace('strandlings-', '')),
        description: o.description,
        runtime: lambda.Runtime.PROVIDED_AL2023,
        architecture: lambda.Architecture.ARM_64,
        handler: 'bootstrap',
        code: code(fn),
        memorySize: o.memory,
        timeout: Duration.seconds(o.timeout),
        tracing: lambda.Tracing.ACTIVE,
        logGroup: logGroup(fn),
        environment: {
          RUST_LOG: 'info,strands=warn',
          STAGE: stage,
          TABLE_NAME: this.table.tableName,
          MODEL_ID: modelId,
          MAX_INFERENCES_PER_DEVICE_PER_HOUR: String(maxPerDevice),
          MAX_INFERENCES_GLOBAL_PER_MINUTE: String(maxGlobal),
          ...o.env,
        },
      });

    const common = { STRANDLINGS_DEMO_MODE: stage === 'prod' ? '0' : '1', DISPLAY_LOCALE: props.locale ?? 'en', BRAIN: 'strands' };
    // Under API Gateway's 30 s limit: up to three short model calls (story, two decisions) fit in 28 s.
    const apiFn = makeFn('strandlings-api', {
      memory: 1024, timeout: 28, description: 'HTTP API: device, owner, presenter and public routes; card and QR rendering',
      env: { ...common, PRESENTER_TOKEN_HASH_PARAM: presenterParamName, PUBLIC_SECRET_PARAM: publicSecretName, AGENT_QUEUE_URL: agentQueue.queueUrl, PUBLIC_BASE_URL: webOrigin, MODEL_TIMEOUT_S: '8' },
    });
    const agentFn = makeFn('strandlings-agent', {
      memory: creatureRuntime ? 256 : 1024, timeout: 60,
      description: creatureRuntime
        ? 'Forwards each queued turn to AgentCore Runtime (one session per creature). Invoked only through the SQS queue'
        : 'One Strands Harness turn for one creature (Amazon Bedrock). Invoked only through the SQS queue',
      env: { ...common, HARNESS_SESSIONS: 'off', MODEL_TIMEOUT_S: '25', ...(creatureRuntime ? { AGENTCORE_RUNTIME_ARN: creatureRuntime.agentRuntimeArn } : {}) },
    });
    const tickFn = makeFn('strandlings-tick', {
      memory: 256, timeout: 30, description: 'Every minute: find creatures whose next cloud decision is due and enqueue one turn each',
      env: { ...common, AGENT_QUEUE_URL: agentQueue.queueUrl },
    });
    const streamFn = makeFn('strandlings-stream', {
      memory: 256, timeout: 30, description: 'DynamoDB Streams to AppSync Events: publishes public-safe dashboard events',
      env: { EVENTS_HTTP_DNS: this.eventsApi.httpDns, EVENTS_NAMESPACE: 'dashboard' },
    });

    // Least privilege, function by function.
    this.table.grantReadWriteData(apiFn);
    presenterParam.grantRead(apiFn);
    publicSecretParam.grantRead(apiFn);
    agentQueue.grantSendMessages(apiFn);
    if (creatureRuntime) {
      creatureRuntime.grantInvokeRuntime(agentFn); // the only thing the forwarder may do: invoke this runtime
    } else {
      this.table.grantReadWriteData(agentFn);
      agentFn.addToRolePolicy(bedrockInvoke());
    }
    apiFn.addToRolePolicy(bedrockInvoke()); // the API Lambda also runs short model calls (quest story, decisions)
    this.table.grantReadWriteData(tickFn); // reads the config and claims due creatures with a conditional update
    agentQueue.grantSendMessages(tickFn);
    this.eventsApi.grantPublish(streamFn);
    this.eventsApi.grantConnect(streamFn);

    // Bounded model concurrency: the SQS event source maximum, NOT reserved concurrency (which also breaks in low-quota accounts).
    agentFn.addEventSource(new sources.SqsEventSource(agentQueue, { batchSize: 1, maxConcurrency: agentConcurrency, reportBatchItemFailures: true }));
    streamFn.addEventSource(new sources.DynamoEventSource(this.table, {
      startingPosition: lambda.StartingPosition.LATEST,
      batchSize: 100,
      maxBatchingWindow: Duration.seconds(1),
      bisectBatchOnError: true,
      retryAttempts: 3,
      reportBatchItemFailures: true,
      onFailure: new sources.SqsDlq(streamDlq),
      filters: [lambda.FilterCriteria.filter({ eventName: ['INSERT'], dynamodb: { Keys: { pk: { S: [{ prefix: 'EVENT#' }] } } } })],
    }));

    // ---------------------------------------------------------------- the minute tick (EventBridge Scheduler, no servers)
    const schedulerRole = new iam.Role(this, 'SchedulerRole', { assumedBy: new iam.ServicePrincipal('scheduler.amazonaws.com') });
    tickFn.grantInvoke(schedulerRole);
    new scheduler.CfnSchedule(this, 'TickSchedule', {
      name: name('tick'),
      description: 'Cloud decision cadence. Disable to stop all autonomous model calls.',
      scheduleExpression: 'rate(1 minute)',
      flexibleTimeWindow: { mode: 'OFF' },
      state: props.cloudDecisionsEnabled === false || (props.cloudDecisionsEnabled === undefined && stage === 'dev') ? 'DISABLED' : 'ENABLED',
      target: { arn: tickFn.functionArn, roleArn: schedulerRole.roleArn, retryPolicy: { maximumRetryAttempts: 0 } },
    });

    // ---------------------------------------------------------------- HTTP API (API Gateway HTTP API; Function URLs are not used)
    this.httpApi = new apigw.HttpApi(this, 'Api', {
      apiName: name('api'),
      createDefaultStage: false,
      corsPreflight: {
        allowOrigins: [webOrigin],
        allowMethods: [apigw.CorsHttpMethod.ANY],
        allowHeaders: ['authorization', 'content-type', 'x-device-token', 'x-owner-token', 'x-presenter-name'],
        exposeHeaders: ['x-card-sha256'],
        maxAge: Duration.hours(1),
      },
    });
    const accessLogs = new logs.LogGroup(this, 'ApiAccessLogs', { retention: logs.RetentionDays.TWO_WEEKS, removalPolicy: RemovalPolicy.DESTROY });
    new apigw.HttpStage(this, 'ApiStage', {
      httpApi: this.httpApi,
      stageName: '$default',
      autoDeploy: true,
      detailedMetricsEnabled: true,
      throttle: { rateLimit: props.apiRateLimit ?? 50, burstLimit: props.apiBurstLimit ?? 100 },
      accessLogSettings: { destination: new apigw.LogGroupLogDestination(accessLogs) },
    });
    const integration = new integrations.HttpLambdaIntegration('ApiIntegration', apiFn);
    this.httpApi.addRoutes({ path: '/{proxy+}', methods: [apigw.HttpMethod.ANY], integration });
    this.httpApi.addRoutes({ path: '/', methods: [apigw.HttpMethod.GET], integration });

    // ---------------------------------------------------------------- observability and spend alerts
    const alarms = new sns.Topic(this, 'Alarms', { topicName: name('alarms'), enforceSSL: true });
    if (props.alertEmail) alarms.addSubscription(new subs.EmailSubscription(props.alertEmail));
    const alarmOn = (id: string, metric: cw.IMetric, threshold: number, description: string) => {
      const a = new cw.Alarm(this, `Alarm${id}`, { metric, threshold, evaluationPeriods: 1, comparisonOperator: cw.ComparisonOperator.GREATER_THAN_OR_EQUAL_TO_THRESHOLD, treatMissingData: cw.TreatMissingData.NOT_BREACHING, alarmDescription: description });
      a.addAlarmAction(new cwActions.SnsAction(alarms));
    };
    const errors = (f: lambda.Function) => f.metricErrors({ period: Duration.minutes(5), statistic: 'Sum' });
    alarmOn('ApiErrors', errors(apiFn), 5, 'API Lambda errors');
    alarmOn('AgentErrors', errors(agentFn), 3, 'Agent Lambda errors (model or tool failures)');
    alarmOn('StreamErrors', errors(streamFn), 3, 'Dashboard publisher errors');
    alarmOn('AgentDlq', agentDlq.metricApproximateNumberOfMessagesVisible({ period: Duration.minutes(5) }), 1, 'Model turns that failed twice');
    alarmOn('StreamDlq', streamDlq.metricApproximateNumberOfMessagesVisible({ period: Duration.minutes(5) }), 1, 'Dashboard events that could not be published');
    alarmOn('Api5xx', new cw.Metric({ namespace: 'AWS/ApiGateway', metricName: '5xx', dimensionsMap: { ApiId: this.httpApi.apiId }, period: Duration.minutes(5), statistic: 'Sum' }), 5, 'HTTP API 5xx');
    alarmOn('AgentConcurrencyThrottles', agentFn.metricThrottles({ period: Duration.minutes(5), statistic: 'Sum' }), 1, 'Agent Lambda throttled (account concurrency exhausted)');

    new cw.Dashboard(this, 'Dashboard', {
      dashboardName: name('overview'),
      widgets: [
        [new cw.GraphWidget({ title: 'Invocations', left: [apiFn, agentFn, tickFn, streamFn].map((f) => f.metricInvocations({ period: Duration.minutes(1) })), width: 12 }),
          new cw.GraphWidget({ title: 'Errors and throttles', left: [apiFn, agentFn, streamFn].flatMap((f) => [f.metricErrors(), f.metricThrottles()]), width: 12 })],
        [new cw.GraphWidget({ title: 'Agent turn duration (ms)', left: [agentFn.metricDuration({ statistic: 'p50' }), agentFn.metricDuration({ statistic: 'p99' })], width: 12 }),
          new cw.GraphWidget({ title: 'Queue depth', left: [agentQueue.metricApproximateNumberOfMessagesVisible(), agentDlq.metricApproximateNumberOfMessagesVisible()], width: 12 })],
      ],
    });

    if (props.alertEmail && props.monthlyBudgetUsd) {
      // A budget alert is a notification, not a spend limit. The enforced limits are the inference caps and the SQS concurrency.
      new budgets.CfnBudget(this, 'Budget', {
        budget: { budgetName: name('monthly'), budgetType: 'COST', timeUnit: 'MONTHLY', budgetLimit: { amount: props.monthlyBudgetUsd, unit: 'USD' } },
        notificationsWithSubscribers: [80, 100].map((threshold) => ({
          notification: { notificationType: 'ACTUAL', comparisonOperator: 'GREATER_THAN', threshold, thresholdType: 'PERCENTAGE' },
          subscribers: [{ subscriptionType: 'EMAIL', address: props.alertEmail! }],
        })),
      });
    }

    // ---------------------------------------------------------------- outputs
    if (creatureRuntime) {
      new CfnOutput(this, 'AgentRuntimeArn', { value: creatureRuntime.agentRuntimeArn, description: 'AgentCore Runtime that runs the creatures\' turns (one session per creature)' });
      new CfnOutput(this, 'AgentRuntimeId', { value: creatureRuntime.agentRuntimeId });
    }
    new CfnOutput(this, 'ApiUrl', { value: this.httpApi.apiEndpoint, description: 'Base URL for badges, owner app and presenter API' });
    new CfnOutput(this, 'EventsHttpDns', { value: this.eventsApi.httpDns });
    new CfnOutput(this, 'EventsRealtimeDns', { value: this.eventsApi.realtimeDns, description: 'wss://<this>/event/realtime, channel /dashboard/events' });
    new CfnOutput(this, 'EventsSubscribeApiKey', { value: this.eventsApi.apiKeys['dashboard-subscribe']?.attrApiKey ?? '', description: 'Subscribe-only key for the read-only dashboard. Publishing needs IAM.' });
    new CfnOutput(this, 'WebAppId', { value: web.attrAppId, description: 'Amplify Hosting app: aws amplify create-deployment / start-deployment' });
    new CfnOutput(this, 'WebUrl', { value: webOrigin });
    new CfnOutput(this, 'PublicSecretParameter', { value: publicSecretName, description: 'Create this SecureString (random 32 bytes) before the first request' });
    new CfnOutput(this, 'PresenterTokenParameter', { value: presenterParamName, description: 'Create this SecureString (sha256 of the presenter token) before the first request' });
  }
}
