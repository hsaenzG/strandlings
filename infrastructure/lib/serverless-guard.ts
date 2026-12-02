import { Annotations, CfnResource, IAspect, Stack } from 'aws-cdk-lib';
import { CfnRuntime } from 'aws-cdk-lib/aws-bedrockagentcore';
import { CfnFunction } from 'aws-cdk-lib/aws-lambda';
import { IConstruct } from 'constructs';

/**
 * The only CloudFormation resource types this project may deploy. Every one is fully managed:
 * no instance, container host, cluster, VPC or always-on endpoint to patch, size or pay for while idle.
 * Adding a type here is a deliberate, reviewed decision (docs/adr/0009-serverless-only-aws.md).
 */
export const ALLOWED_RESOURCE_TYPES: ReadonlySet<string> = new Set([
  'AWS::DynamoDB::Table',
  'AWS::Lambda::Function',
  'AWS::Lambda::EventSourceMapping',
  'AWS::Lambda::EventInvokeConfig',
  'AWS::Lambda::Permission',
  'AWS::IAM::Role',
  'AWS::IAM::Policy',
  'AWS::SQS::Queue',
  'AWS::SQS::QueuePolicy',
  'AWS::ApiGatewayV2::Api',
  'AWS::ApiGatewayV2::Integration',
  'AWS::ApiGatewayV2::Route',
  'AWS::ApiGatewayV2::Stage',
  'AWS::AppSync::Api',
  'AWS::AppSync::ApiKey',
  'AWS::AppSync::ChannelNamespace',
  'AWS::Scheduler::Schedule',
  'AWS::Logs::LogGroup',
  'AWS::CloudWatch::Alarm',
  'AWS::CloudWatch::Dashboard',
  'AWS::SNS::Topic',
  'AWS::SNS::TopicPolicy',
  'AWS::SNS::Subscription',
  'AWS::Budgets::Budget',
  'AWS::Amplify::App',
  'AWS::Amplify::Branch',
  // AgentCore Runtime: serverless microVM sessions, billed only while they work and released when idle.
  'AWS::BedrockAgentCore::Runtime',
  'AWS::BedrockAgentCore::RuntimeEndpoint',
  'AWS::CDK::Metadata',
]);

/** Services that are explicitly out, with the reason, so a rejected change explains itself. */
export const FORBIDDEN_PREFIXES: ReadonlyArray<readonly [string, string]> = [
  ['AWS::EC2::', 'EC2, VPCs, NAT gateways and security groups are servers or always-on network: Lambda needs no VPC here'],
  ['AWS::ECS::', 'ECS/Fargate keeps tasks running while idle'],
  ['AWS::EKS::', 'Kubernetes is not serverless'],
  ['AWS::ElasticLoadBalancing', 'load balancers bill per hour'],
  ['AWS::RDS::', 'RDS/Aurora provisioned instances are not serverless'],
  ['AWS::ElastiCache::', 'ElastiCache nodes are always on'],
  ['AWS::OpenSearchService::', 'OpenSearch domains are always on'],
  ['AWS::MSK::', 'MSK brokers are always on'],
  ['AWS::Kinesis::', 'provisioned streams bill per shard-hour; DynamoDB Streams and SQS cover this'],
  ['AWS::S3::', 'no S3 website hosting (Amplify Hosting serves the web app); add S3 only for data with an ADR'],
  ['AWS::CloudFront::', 'the web app is served by Amplify Hosting'],
  ['AWS::AutoScaling::', 'Auto Scaling groups manage instances'],
];

const MAX_LAMBDA_TIMEOUT_S = 60;
const MAX_LAMBDA_MEMORY_MB = 1024;

/** Aspect that turns any non-serverless resource or unsafe Lambda setting into a synth-time error. */
export class ServerlessGuard implements IAspect {
  visit(node: IConstruct): void {
    if (node instanceof CfnFunction) this.checkFunction(node);
    if (node instanceof CfnRuntime) this.checkRuntime(node);
    if (!(node instanceof CfnResource)) return;
    const type = node.cfnResourceType;
    if (type.startsWith('Custom::')) {
      Annotations.of(node).addError(`Custom resource ${type}: custom resources run extra Lambdas at deploy time; avoid them (ADR 0009)`);
      return;
    }
    const forbidden = FORBIDDEN_PREFIXES.find(([prefix]) => type.startsWith(prefix));
    if (forbidden) {
      Annotations.of(node).addError(`${type} is not allowed: ${forbidden[1]} (ADR 0009)`);
    } else if (!ALLOWED_RESOURCE_TYPES.has(type)) {
      Annotations.of(node).addError(`${type} is not on the serverless allowlist (infrastructure/lib/serverless-guard.ts)`);
    }
  }

  /** AgentCore Runtime stays serverless: public network (no VPC, NAT or endpoints), IAM auth, no provisioned capacity. */
  private checkRuntime(rt: CfnRuntime): void {
    const err = (m: string) => Annotations.of(rt).addError(m);
    const stack = Stack.of(rt);
    const net = stack.resolve(rt.networkConfiguration) as { networkMode?: string } | undefined;
    if (net && net.networkMode !== 'PUBLIC') err('AgentCore Runtime must use the PUBLIC network mode: VPC mode needs NAT or endpoints, which are always-on (ADR 0010)');
    if (rt.capacityProviderConfiguration !== undefined) err('AgentCore Runtime must not use a capacity provider: provisioned capacity does not scale to zero (ADR 0010)');
    if (rt.filesystemConfigurations !== undefined) err('AgentCore Runtime must not mount a file system: all state lives in DynamoDB (ADR 0010)');
    const life = stack.resolve(rt.lifecycleConfiguration) as { idleRuntimeSessionTimeout?: number } | undefined;
    if (!life || life.idleRuntimeSessionTimeout === undefined || life.idleRuntimeSessionTimeout > 900) err('Set the idle session timeout to at most 900 s, so idle creatures release their microVM');
  }

  private checkFunction(fn: CfnFunction): void {
    const err = (m: string) => Annotations.of(fn).addError(m);
    if (fn.runtime !== 'provided.al2023') err(`Lambda runtime must be provided.al2023 (Rust), got ${fn.runtime}`);
    if (!fn.architectures || fn.architectures[0] !== 'arm64') err('Lambda must be arm64 (Graviton)');
    if (fn.vpcConfig) err('Lambda must not be attached to a VPC (no NAT gateway, no ENIs, no cold-start penalty)');
    if (fn.reservedConcurrentExecutions !== undefined) {
      err('Do not set reserved concurrency: it fails in accounts with the default 10-concurrency limit; bound load with the SQS event source maximum concurrency and DynamoDB counters');
    }
    if (typeof fn.timeout === 'number' && fn.timeout > MAX_LAMBDA_TIMEOUT_S) err(`Lambda timeout ${fn.timeout}s exceeds ${MAX_LAMBDA_TIMEOUT_S}s`);
    if (typeof fn.memorySize === 'number' && fn.memorySize > MAX_LAMBDA_MEMORY_MB) err(`Lambda memory ${fn.memorySize} MB exceeds ${MAX_LAMBDA_MEMORY_MB} MB`);
    if (typeof fn.timeout !== 'number') err('Lambda must set an explicit timeout');
  }
}
