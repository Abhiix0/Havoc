import type { Candidate, Evidence, Indicator, ProjectReport, WarningCode } from "./projectContract";

const warningText: Record<WarningCode, string> = {
  inaccessible: "Could not access this entry.",
  linkSkipped: "Skipped a link or an unavailable filesystem entry.",
  unsupportedName: "Skipped a filename that could not be represented.",
  depthLimit: "Directory depth limit reached.",
  entryLimit: "Directory entry limit reached.",
  manifestLimit: "Manifest inspection limit reached.",
  malformedManifest: "Could not parse this manifest.",
  candidateLimit: "Candidate limit reached.",
};

export function ProjectIntelligence({ report }: { report: ProjectReport }) {
  const info = report.intelligence;
  return (
    <section className="project-card" aria-labelledby="intelligence-heading">
      <h3 id="intelligence-heading">Project intelligence</h3>
      {!report.complete && <p className="project-error">Scan incomplete. Some entries or declarations were skipped.</p>}
      {report.warnings.length > 0 && (
        <details open>
          <summary>Discovery warnings ({report.warnings.length})</summary>
          <ul className="evidence-list">
            {report.warnings.map((warning, index) => (
              <li key={index}><code>{warning.path}</code> · {warningText[warning.code]}</li>
            ))}
          </ul>
        </details>
      )}
      {!info.ecosystems.length && <p>No supported ecosystem was detected in the scanned files.</p>}
      <Indicators title="Ecosystems" items={info.ecosystems} />
      <Indicators title="Language indicators" items={info.languages} />
      <Indicators title="Package-manager indicators" items={info.packageManagers} />
      <Indicators title="Framework indicators" items={info.frameworks} />
      {info.git && <p>Git marker present <code>{info.git.path}</code></p>}
      {info.manifests.length > 0 && (
        <details open>
          <summary>Manifests and declarations</summary>
          <ul className="evidence-list">
            {info.manifests.map((manifest) => (
              <li key={manifest.path}>
                <code>{manifest.path}</code>
                {(manifest.name || manifest.version) && <span> · {[manifest.name, manifest.version].filter(Boolean).join(" ")}</span>}
                {manifest.dependencies.length > 0 && (
                  <p>Declared dependencies {manifest.dependencies.join(", ")}</p>
                )}
              </li>
            ))}
          </ul>
        </details>
      )}
      <Candidates title="Test candidates" items={info.candidates.filter((item) => item.kind === "test")} />
      <Candidates title="Runtime candidates" items={info.candidates.filter((item) => item.kind === "runtime")} />
    </section>
  );
}

function Indicators({ title, items }: { title: string; items: Indicator[] }) {
  if (!items.length) return null;
  return (
    <details>
      <summary>{title}: {items.map((item) => item.name).join(", ")}</summary>
      <ul className="evidence-list">
        {items.map((item) => (
          <li key={item.name}>{item.name} ({item.basis})<EvidenceList evidence={item.evidence} /></li>
        ))}
      </ul>
    </details>
  );
}

function Candidates({ title, items }: { title: string; items: Candidate[] }) {
  return (
    <section className="project-candidates">
      <h4>{title}</h4>
      {items.length === 0 ? <p>No candidate supported by the available evidence.</p> : (
        <ul className="evidence-list">
          {items.map((item) => (
            <li key={JSON.stringify([item.workingDirectory, item.name])}>
              <strong>{item.name}</strong> ({item.confidence}) · <code>{item.workingDirectory}</code>
              {item.command ? (
                <p>Suggested, unexecuted command{" "}
                  <code>{item.command.executable}</code>
                  {item.command.args.map((argument, index) => <code key={index}> {argument}</code>)}
                </p>
              ) : <p>No command suggested.</p>}
              <EvidenceList evidence={item.evidence} />
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function EvidenceList({ evidence }: { evidence: Evidence[] }) {
  return (
    <ul className="evidence-list">
      {evidence.map((item) => (
        <li key={JSON.stringify([item.path, item.detail])}><code>{item.path}</code> · {item.detail}</li>
      ))}
    </ul>
  );
}
