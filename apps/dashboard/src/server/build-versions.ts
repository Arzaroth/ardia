import { appBuildSql, versionsOfBuilds, type BuildVersions } from "../lib/crash-version";
import { query } from "./clickhouse";
import { OTEL_APP_SOURCE, otelLogs, otelRecentDays } from "./sql";

const LOOKBACK_DAYS = 60;

export async function buildVersions(signal?: AbortSignal): Promise<BuildVersions> {
  try {
    return versionsOfBuilds(
      await query(
        `SELECT ${appBuildSql("freeze_images")} AS build, any(toString(AppVersion))
         FROM ${otelLogs(Date.now() - LOOKBACK_DAYS * 86_400_000)}
         WHERE Event = 'app_freeze' AND ${OTEL_APP_SOURCE} AND ${otelRecentDays(LOOKBACK_DAYS)}
         GROUP BY build
         HAVING build != '' AND uniqExact(toString(AppVersion)) = 1`,
        signal,
      ),
    );
  } catch (error) {
    if (!signal?.aborted) console.warn(`[crashes] build IDs unavailable, using the versions reports name: ${error instanceof Error ? error.message : error}`);
    return new Map();
  }
}
