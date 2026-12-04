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
abort "hosted timings must be report-only" unless suite.dig("env", "ZIGCRAFT_BENCHMARK_REPORT_ONLY_TIMING") == "1"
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
      [scenario, {preset: preset, scenario: scenario, duration_s: 5, build: {sampled_scene: "world"},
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
  abort "wrong testbed for #{runner}" unless args.fetch(args.index("--testbed") + 1) == "ubuntu-24.04-lavapipe-world-v2"
  abort "expected Bencher JSON adapter" unless args.fetch(args.index("--adapter") + 1) == "json"
  report = JSON.parse(File.read(args.fetch(args.index("--file") + 1)))
  abort "unexpected benchmark names or measures" unless report == expected_report
end
puts "Bencher publication uses a runner-specific testbed and all 12 scenario measurements."
