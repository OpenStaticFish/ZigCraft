# Exercise the required jobs' actual shell steps and needs bindings without
# starting any of the compilers or graphics runners they depend on.
require "yaml"
require "tmpdir"

jobs = YAML.safe_load_file(".github/workflows/build.yml", aliases: true).fetch("jobs")
router = YAML.safe_load_file(".github/workflows/ci-changes.yml", aliases: true)
job_outputs = router.fetch("jobs").fetch("classify").fetch("outputs")
# Psych parses the unquoted workflow trigger key `on` as boolean true.
trigger = router.fetch("on") { router.fetch(true) }
workflow_outputs = trigger.fetch("workflow_call").fetch("outputs")
%w[game fmt graphics shaders coverage affected roots].each do |flag|
  abort "Classifier job misroutes #{flag}" unless job_outputs.fetch(flag) == "${{ steps.filter.outputs.#{flag} }}"
  abort "Reusable workflow misroutes #{flag}" unless workflow_outputs.fetch(flag).fetch("value") == "${{ jobs.classify.outputs.#{flag} }}"
end
routes = {
  "docs" => [],
  "affected Rust packages" => %w[affected],
  "game" => %w[game fmt graphics],
  "shader baseline" => %w[shaders],
  "game and shader checker" => %w[game fmt graphics shaders],
  "graphics runner" => %w[graphics],
}
selectors = {
  "affected" => "affected",
  "fmt" => "fmt",
  "compile" => "game",
  "unit-test-matrix" => "game",
  "shader-validation" => "shaders",
  "integration-test" => "graphics",
}
selectors.each do |name, flag|
  job = jobs.fetch(name)
  abort "#{name} must start after classification alone" unless Array(job.fetch("needs")) == ["changes"]
  abort "#{name} ignores #{flag}" unless job.fetch("if") == "needs.changes.outputs.#{flag} == 'true'"
end

def run_gate(job, results, outputs)
  raise "gate must run after failures and skips" unless job.fetch("if") == "always()"
  bindings = {}
  job.fetch("needs").each do |dependency|
    bindings["needs.#{dependency}.result"] = results.fetch(dependency)
    next unless dependency == "changes"

    outputs.each do |flag, value|
      bindings["needs.changes.outputs.#{flag}"] = value
    end
  end
  step = job.fetch("steps").fetch(0)
  env = step.fetch("env").transform_values do |template|
    template.gsub(/\$\{\{ (.*?) \}\}/) { bindings.fetch(Regexp.last_match(1)) }
  end
  system(env, "bash", "-e", "-c", step.fetch("run"), out: File::NULL)
end

routes.each do |route, selected|
  outputs = selectors.values.uniq.to_h { |flag| [flag, selected.include?(flag).to_s] }
  results = selectors.transform_values { |flag| selected.include?(flag) ? "success" : "skipped" }
  results.merge!("changes" => "success", "build" => "success")
  { "build" => %w[changes fmt compile affected],
    "unit-test" => %w[changes build unit-test-matrix shader-validation integration-test] }.each do |gate, inputs|
    job = jobs.fetch(gate)
    abort "#{route}: #{gate} rejected expected results" unless run_gate(job, results, outputs)
    inputs.filter_map { |input| selectors[input] }.each do |flag|
      if run_gate(job, results, outputs.merge(flag => ""))
        abort "#{route}: #{gate} accepted missing #{flag} output"
      end
    end
    inputs.select { |input| results.fetch(input) == "success" }.each do |input|
      %w[failure cancelled skipped].each do |status|
        if run_gate(job, results.merge(input => status), outputs)
          abort "#{route}: #{gate} accepted #{status} from #{input}"
        end
      end
    end
  end
end
puts "Scheduling and required gates passed for #{routes.keys.join(', ')}."

# Exercise the same composite action as the integration job. The Rust runner
# puts its offscreen and presentation output in a single log.
step = jobs.fetch("integration-test").fetch("steps").find do |s|
  s["uses"] == "./.github/actions/check-vulkan-log"
end
log = step.fetch("with").fetch("log-file")
action = YAML.safe_load_file(File.join(__dir__, "..", step.fetch("uses"), "action.yml"))
scan = action.fetch("runs").fetch("steps").first.fetch("run")
Dir.mktmpdir do |dir|
  path = File.join(dir, log)
  check = lambda do |scenario, expected, script = scan|
    ok = system({"LOG_FILE" => log}, "bash", "-e", "-c", script, chdir: dir, out: File::NULL, err: File::NULL)
    abort "Unexpected Vulkan scan result: #{scenario}" unless ok == expected
  end
  check.call("missing log", false)
  File.write(path, "")
  check.call("empty log", false)
  File.write(path, "ok\n")
  check.call("clean", true)
  check.call("scanner failure", false, "grep() { return 2; }\n#{scan}")
  ["VUID-test", "Validation Error", "validation failed"].each do |message|
    File.write(path, "#{message}\n")
    check.call(message, false)
  end
end
puts "Vulkan log checks passed."
