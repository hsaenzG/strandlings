#!/usr/bin/env bash
# Removes everything the deploy created (outside prod the table and queues are DESTROY, so data goes too).
set -euo pipefail
cd "$(dirname "$0")/.."
export AWS_PROFILE="${AWS_PROFILE:-free-tier-Strands}"
STAGE="${STAGE:-demo}"
REGION="${AWS_REGION:-$(aws configure get region --profile "$AWS_PROFILE" 2>/dev/null || true)}"
export AWS_REGION="${REGION:-us-east-2}" AWS_DEFAULT_REGION="${REGION:-us-east-2}" CDK_DEFAULT_REGION="${REGION:-us-east-2}"
export CDK_DEFAULT_ACCOUNT="$(aws sts get-caller-identity --query Account --output text)"
read -r -p "Destroy stack Strandlings-$STAGE in account $CDK_DEFAULT_ACCOUNT ($AWS_REGION)? [y/N] " yes
[ "$yes" = y ] || exit 1
( cd infrastructure && SKIP=1 npx cdk destroy "Strandlings-$STAGE" -c "stage=$STAGE" -c stubLambdas=true --force )
aws ssm delete-parameter --name "/strandlings/$STAGE/presenter-token-sha256" 2>/dev/null || true
aws ssm delete-parameter --name "/strandlings/$STAGE/public-secret" 2>/dev/null || true
echo "Destroyed. The CDKToolkit bootstrap stack is shared and was left in place."
