require "json"
require "tmpdir"
require "yaml"

workflow = YAML.safe_load_file(".github/workflows/benchmark.yml")
job = workflow.fetch("jobs").fetch("benchmark")
runner = job.fetch("runs-on")
abort "expected the GitHub-hosted ubuntu-24.04 runner" unless runner == "ubuntu-24.04"
steps = job.fetch("steps")
suite = steps.find { |s| s["id"] == "suite" }
abort "benchmark runner metadata must match runs-on" unless suite.dig("env", "ZIGCRAFT_BENCHMARK_RUNNER") == runner
run = suite.fetch("with").fetch("command")
abort "expected the Cargo matrix" unless run.include?("cargo xtask matrix")
abort "hosted timings must be report-only" unless run.include?("--report-only-timing")
baseline = steps.find { |s| s["id"] == "baseline" }
abort "missing full GPU baseline check" unless baseline.fetch("run").include?("cargo xtask baseline assemble --require-complete-gpu")
abort "missing matrix validation" unless baseline.fetch("run").include?("cargo xtask baseline validate")
abort "cannot publish failed measurements" unless baseline.fetch("if").include?("steps.suite.outcome == 'success'") &&
  baseline.fetch("if").include?("steps.validation.outcome == 'success'")
step = steps.find { |s| s["name"] == "Publish Bencher trends" }
# Capture the CLI arguments from the shipped workflow step without contacting Bencher.
command = "bencher() { printf '%s\\n' \"$@\" > arguments; }\n" + step.fetch("run")

Dir.mktmpdir do |dir|
  expected_report = {}
  results = %w[low medium high].to_h do |preset|
    scenarios = %w[stationary traversal rapid-turn teleport-eviction].to_h do |scenario|
      fps = expected_report.size + 1
      expected_report["#{preset}/#{scenario}/5s"] = {
        "fps-p1" => {"value" => fps}, "fps-avg" => {"value" => fps + 1},
        "gpu-total-avg-ms" => {"value" => 10}, "draw-calls-avg" => {"value" => 100},
      }
      [scenario, {preset: preset, scenario: scenario, duration_s: 5, build: {sampled_scene: "world", mode: "release", timing_limits_enforced: false},
                  provenance: {rust_toolchain: "rustc fixture"},
                  frame_time_method: "uncapped-wall-clock", fps: {p1: fps, avg: fps + 1},
                  gpu_ms: {total: {avg: 10}}, draw_calls_avg: 100}]
    end
    [preset, scenarios]
  end
  File.write(File.join(dir, "benchmark-baseline.json"), JSON.generate(results: results))
  env = {"BENCHER_TESTBED" => step.fetch("env").fetch("BENCHER_TESTBED"),
         "BENCHER_PROJECT" => "fixture", "BENCHER_BRANCH" => "dev", "RUNNER_TEMP" => dir}
  abort "publication failed" unless system(env, "bash", "-euo", "pipefail", "-c", command, chdir: dir)
  args = File.readlines(File.join(dir, "arguments"), chomp: true)
  abort "trend alerts must not fail the hosted benchmark" if args.include?("--err") || args.include?("--error-on-alert")
  abort "wrong testbed for #{runner}" unless args.fetch(args.index("--testbed") + 1) == "ubuntu-24.04-lavapipe-rust-world-v1"
  abort "expected Bencher JSON adapter" unless args.fetch(args.index("--adapter") + 1) == "json"
  report = JSON.parse(File.read(args.fetch(args.index("--file") + 1)))
  abort "unexpected benchmark names or measures" unless report == expected_report

  # A single incompatible cell must stop the entire publication before
  # Bencher sees any measurements. Keep the CLI stubbed in every case.
  File.delete(File.join(dir, "arguments"))
  sample = results.fetch("low").fetch("traversal")
  [
    [:provenance, :rust_toolchain, nil],
    [:provenance, :rust_toolchain, "different compiler"],
    [:build, :mode, "debug"],
    [:build, :timing_limits_enforced, true],
    [:build, :sampled_scene, "menu"],
  ].each do |section, field, invalid|
    original = sample.fetch(section).fetch(field)
    sample[section][field] = invalid
    File.write(File.join(dir, "benchmark-baseline.json"), JSON.generate(results: results))
    accepted = system(env, "bash", "-euo", "pipefail", "-c", command, chdir: dir, err: File::NULL)
    abort "published incompatible #{field}" if accepted || File.exist?(File.join(dir, "arguments"))
    sample[section][field] = original
  end
end
puts "Bencher publication uses a runner-specific testbed and all 12 scenario measurements."
