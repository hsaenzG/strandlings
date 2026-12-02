#!/usr/bin/env bash
# Deploys the serverless Strandlings stack and publishes the web app to Amplify Hosting.
#
#   AWS_PROFILE=free-tier-Strands tools/deploy-aws.sh            # stage "demo"
#   STAGE=dev LOCALE=ja tools/deploy-aws.sh
#
# Creates billable resources (all pay-per-use). Needs valid credentials: `aws login --profile <profile>` first.
# Safe to re-run. Teardown: tools/destroy-aws.sh
set -euo pipefail

cd "$(dirname "$0")/.."
export AWS_PROFILE="${AWS_PROFILE:-free-tier-Strands}"
STAGE="${STAGE:-demo}"
LOCALE="${LOCALE:-en}"
REGION="${AWS_REGION:-$(aws configure get region --profile "$AWS_PROFILE" 2>/dev/null || true)}"
REGION="${REGION:-us-east-2}"
export AWS_REGION="$REGION" AWS_DEFAULT_REGION="$REGION" CDK_DEFAULT_REGION="$REGION"
STACK="Strandlings-$STAGE"
TOKEN_FILE="$HOME/.strandlings/$STAGE.token"

say() { printf '\n== %s\n' "$*"; }

say "Credentials"
ACCOUNT="$(aws sts get-caller-identity --query Account --output text)" || { echo "Run: aws login --profile $AWS_PROFILE" >&2; exit 1; }
export CDK_DEFAULT_ACCOUNT="$ACCOUNT"
echo "account $ACCOUNT, region $REGION, profile $AWS_PROFILE, stack $STACK"

say "Presenter token (kept outside the repository: $TOKEN_FILE)"
mkdir -p "$(dirname "$TOKEN_FILE")" && chmod 700 "$(dirname "$TOKEN_FILE")"
if [ -n "${STRANDLINGS_PRESENTER_TOKEN:-}" ]; then printf %s "$STRANDLINGS_PRESENTER_TOKEN" >"$TOKEN_FILE"; fi
if [ ! -s "$TOKEN_FILE" ]; then python3 -c 'import secrets;print(secrets.token_hex(24),end="")' >"$TOKEN_FILE"; fi
chmod 600 "$TOKEN_FILE"
PRESENTER_TOKEN="$(cat "$TOKEN_FILE")"

say "Secrets in SSM Parameter Store (created once, never in a template)"
put_param() { # name value
  if aws ssm get-parameter --name "$1" >/dev/null 2>&1; then echo "exists: $1"; else
    aws ssm put-parameter --name "$1" --type SecureString --value "$2" >/dev/null && echo "created: $1"; fi
}
put_param "/strandlings/$STAGE/presenter-token-sha256" "$(printf %s "$PRESENTER_TOKEN" | shasum -a 256 | cut -d' ' -f1)"
put_param "/strandlings/$STAGE/public-secret" "$(python3 -c 'import secrets;print(secrets.token_hex(32),end="")')"
# if the token file changed since the parameter was created, keep them in sync
aws ssm put-parameter --name "/strandlings/$STAGE/presenter-token-sha256" --type SecureString --overwrite --value "$(printf %s "$PRESENTER_TOKEN" | shasum -a 256 | cut -d' ' -f1)" >/dev/null

say "Rust Lambdas (arm64)"
if [ "${SKIP_BUILD:-0}" != "1" ]; then cargo lambda build --release --arm64 -p strandlings-lambda; fi
for f in api agent tick stream runtime; do test -x "target/lambda/strandlings-$f/bootstrap" || { echo "missing target/lambda/strandlings-$f/bootstrap" >&2; exit 1; }; done

# The agent turn runs in Amazon Bedrock AgentCore Runtime (AGENTCORE=0 keeps it inside the agent Lambda instead).
AGENTCORE="${AGENTCORE:-1}"
if [ "$AGENTCORE" = "1" ]; then
  say "AgentCore Runtime image (linux/arm64)"
  cp target/lambda/strandlings-runtime/bootstrap infrastructure/runtime-image/strandlings-runtime
  if ! docker info >/dev/null 2>&1; then
    echo "Docker is not running: starting Docker Desktop (the CDK builds the runtime image with it)"
    open -a Docker
    for i in $(seq 1 60); do docker info >/dev/null 2>&1 && break; sleep 3; done
    docker info >/dev/null 2>&1 || { echo "Docker did not start. Start it and rerun, or deploy without AgentCore: AGENTCORE=0 tools/deploy-aws.sh" >&2; exit 1; }
  fi
fi

say "CDK"
( cd infrastructure && npm install --silent )
if ! aws cloudformation describe-stacks --stack-name CDKToolkit >/dev/null 2>&1; then
  echo "CDK is not bootstrapped in $ACCOUNT/$REGION: bootstrapping (creates the CDKToolkit stack: an asset bucket and roles)"
  ( cd infrastructure && npx cdk bootstrap "aws://$ACCOUNT/$REGION" )
fi
EXTRA=()
[ -n "${ALERT_EMAIL:-}" ] && EXTRA+=(-c "alertEmail=$ALERT_EMAIL")
[ -n "${MONTHLY_BUDGET_USD:-}" ] && EXTRA+=(-c "monthlyBudgetUsd=$MONTHLY_BUDGET_USD")
[ "$AGENTCORE" = "0" ] && EXTRA+=(-c "agentCore=false")
( cd infrastructure && npx cdk deploy "$STACK" -c "stage=$STAGE" -c "locale=$LOCALE" ${EXTRA[@]+"${EXTRA[@]}"} --require-approval never --outputs-file ../target/cdk-outputs.json )

if [ "$AGENTCORE" = "1" ]; then
  say "AgentCore Runtime"
  RUNTIME_ARN="$(python3 -c "import json;print(json.load(open('target/cdk-outputs.json'))['$STACK']['AgentRuntimeArn'])")"
  RUNTIME_ID="$(python3 -c "import json;print(json.load(open('target/cdk-outputs.json'))['$STACK']['AgentRuntimeId'])")"
  echo "runtime $RUNTIME_ARN"
  # The service creates this log group on first use, without a retention: keep it to two weeks like the Lambdas.
  aws logs put-retention-policy --log-group-name "/aws/bedrock-agentcore/runtimes/${RUNTIME_ID}-DEFAULT" --retention-in-days 14 2>/dev/null \
    && echo "log retention set to 14 days" || echo "log group not created yet: it appears after the first invocation (rerun this deploy, or: aws logs put-retention-policy ...)"
fi

say "Web app"
out() { python3 -c "import json,sys;print(json.load(open('target/cdk-outputs.json'))['$STACK']['$1'])"; }
API_URL="$(out ApiUrl)"; EVENTS_HTTP="$(out EventsHttpDns)"; EVENTS_RT="$(out EventsRealtimeDns)"; EVENTS_KEY="$(out EventsSubscribeApiKey)"
APP_ID="$(out WebAppId)"; WEB_URL="$(out WebUrl)"
rm -rf target/web && mkdir -p target/web/assets
cp -R web/. target/web/
cp assets/sprites.json assets/font5x7.json target/web/assets/
cat >target/web/config.js <<EOF
window.STRANDLINGS = { api: "${API_URL%/}", events: { httpDns: "$EVENTS_HTTP", realtimeDns: "$EVENTS_RT", apiKey: "$EVENTS_KEY", channel: "/dashboard/events" } };
EOF
( cd target/web && rm -f ../web.zip && zip -qr ../web.zip . )
JOB="$(aws amplify create-deployment --app-id "$APP_ID" --branch-name main)"
UPLOAD_URL="$(printf %s "$JOB" | python3 -c 'import json,sys;print(json.load(sys.stdin)["zipUploadUrl"])')"
JOB_ID="$(printf %s "$JOB" | python3 -c 'import json,sys;print(json.load(sys.stdin)["jobId"])')"
curl -sS -X PUT -H 'Content-Type: application/zip' --data-binary @target/web.zip "$UPLOAD_URL" >/dev/null
aws amplify start-deployment --app-id "$APP_ID" --branch-name main --job-id "$JOB_ID" >/dev/null
for i in $(seq 1 40); do
  S="$(aws amplify get-job --app-id "$APP_ID" --branch-name main --job-id "$JOB_ID" --query job.summary.status --output text)"
  echo "amplify deployment: $S"; [ "$S" = SUCCEED ] && break; [ "$S" = FAILED ] && { echo "Amplify deployment failed" >&2; exit 1; }; sleep 5
done

say "Done"
cat <<EOF
API         $API_URL
Dashboard   $WEB_URL/dashboard.html
Simulator   $WEB_URL/sim.html
Owner app   $WEB_URL/owner.html
Presenter token: $TOKEN_FILE

Smoke test:  python3 tools/remote-demo.py --api ${API_URL%/} --token "\$(cat $TOKEN_FILE)"
Teardown:    tools/destroy-aws.sh
EOF
