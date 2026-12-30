import type { Project } from "~/api/types";
import { basename, samePath } from "./format";

/** For projects that share a name, the nearest folder above each that none of the others has at
 * that height: `api` in `northwind/services` and in `contoso/services` are told apart by
 * `northwind` and `contoso`. */
export function projectPlaces(projects: readonly Pick<Project, "name" | "path">[]): Map<string, string> {
  const named = new Map<string, { path: string; parents: string[] }[]>();
  for (const { name, path } of projects) {
    const key = name.toLowerCase();
    const parents = path.split(/[\\/]/).filter(Boolean).reverse().slice(1);
    named.set(key, [...(named.get(key) ?? []), { path, parents }]);
  }
  const places = new Map<string, string>();
  for (const same of named.values()) {
    if (same.length < 2) continue;
    for (const project of same) {
      const others = same.filter((other) => other !== project);
      const own = project.parents.find((parent, at) => others.every((other) => other.parents[at]?.toLowerCase() !== parent.toLowerCase()));
      places.set(project.path, own ?? project.parents.slice().reverse().join("/"));
    }
  }
  return places;
}

/** The project a folder belongs to, told apart from others of its name. */
export function projectLabel(projects: readonly Pick<Project, "name" | "path">[], cwd: string): string {
  const project = projects.find((project) => samePath(project.path, cwd));
  if (!project) return basename(cwd) || cwd;
  const place = projectPlaces(projects.filter((other) => other.name.toLowerCase() === project.name.toLowerCase())).get(project.path);
  return place ? `${project.name} · ${place}` : project.name;
}
