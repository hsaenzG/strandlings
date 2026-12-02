# The Strandlings agent turn as an Amazon Bedrock AgentCore Runtime container (HTTP protocol, port 8080, ARM64).
# The binary is the same Rust code that ran in the agent Lambda, built by `make lambdas` (cargo lambda, linux/arm64)
# and copied here as `strandlings-runtime` by tools/deploy-aws.sh. No secrets are baked in: the runtime reads its
# configuration from environment variables and its credentials from the execution role.
FROM public.ecr.aws/amazonlinux/amazonlinux:2023
COPY strandlings-runtime /usr/local/bin/strandlings-runtime
USER 1001:1001
ENV PORT=8080 RUST_LOG=info,strands=warn
EXPOSE 8080
CMD ["/usr/local/bin/strandlings-runtime"]
