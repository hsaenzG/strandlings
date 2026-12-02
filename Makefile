# Strandlings. Run `make test` first.
.PHONY: test demo demo-live serve assets probe clean infra-test infra-synth lambdas deploy

test:
	cargo test --workspace
	$(MAKE) -C firmware test

demo:
	@STRANDLINGS_BRAIN=offline cargo run -q -p strandlings-server -- demo 0 2>/dev/null

# Needs AWS credentials with Bedrock access: AWS_PROFILE=... AWS_REGION=us-east-2 make demo-live
demo-live:
	@STRANDLINGS_BRAIN=strands cargo run -q -p strandlings-server -- demo 0 2>/dev/null

serve:
	cargo run -q -p strandlings-server -- serve

assets:
	node tools/gen-sprites.mjs
	node tools/gen-firmware-assets.mjs
	python3 -c "print('font5x7.json is exported from render.rs glyphs; keep both in sync')"

probe:
	cargo run -q -p strandlings-agent --example live_probe

clean:
	cargo clean
	$(MAKE) -C firmware clean

infra-test:
	cd infrastructure && npm install --silent && npm test

infra-synth:
	cd infrastructure && npm install --silent && npm run synth

lambdas:
	cargo lambda build --release --arm64 -p strandlings-lambda
	cp target/lambda/strandlings-runtime/bootstrap infrastructure/runtime-image/strandlings-runtime

# Needs a valid session: aws login --profile free-tier-Strands
deploy:
	AWS_PROFILE=$${AWS_PROFILE:-free-tier-Strands} tools/deploy-aws.sh
