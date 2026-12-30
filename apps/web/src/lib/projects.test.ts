import { expect, it } from "vitest";
import { projectLabel, projectPlaces } from "./projects";

it("tells projects of one name apart by the nearest folder that differs", () => {
  const projects = ["/w/northwind/services/api", "/w/contoso/platform/services/api", "/w/web", "/x/api"].map((path) => ({ path, name: path.split("/").at(-1)! }));
  expect([...projectPlaces(projects)]).toEqual([
    ["/w/northwind/services/api", "northwind"],
    ["/w/contoso/platform/services/api", "platform"],
    ["/x/api", "x"],
  ]);
  expect(projectLabel(projects, "/w/web")).toBe("web");
  expect(projectLabel(projects, "/x/api/")).toBe("api · x");
});
