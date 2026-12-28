/**
 * Verification Certificate Store
 * 
 * Persistent storage for verification certificates and reasoning traces.
 * Enables auditability, replay, and analysis of verification decisions.
 */

import { Global } from "@/runtime/context/global";
import { Instance } from "@/runtime/context/project/instance";
import { Log } from "@/shared/util/log";
import path from "path";
import fs from "fs/promises";
import type { VerificationCertificate } from "../semi-formal-verifier";
import type { OrchestratedVerificationResult } from "../verification-orchestrator";

const log = Log.create({ service: "runtime.verification.store" });

// ============================================================================
// Types
// ============================================================================

export interface StoredVerification {
  /** Unique identifier */
  id: string;
  
  /** Session that performed the verification */
  sessionId: string;
  
  /** When the verification was performed */
  timestamp: string;
  
  /** Type of verification */
  type: "patch_equivalence" | "fault_localization" | "code_qa" | "general";
  
  /** The certificate generated */
  certificate: VerificationCertificate;
  
  /** Result summary */
  result: {
    passed: boolean;
    confidence: "high" | "medium" | "low";
    methodsUsed: string[];
  };
  
  /** Associated files/patches */
  artifacts?: {
    library?: { id: string; version: number; sessionId: string };
    patches?: Array<{ path: string; hash: string }>;
    testFiles?: string[];
  };
  
  /** Optional tags for categorization */
  tags?: string[];
  
  /** Whether this verification was later confirmed correct */
  confirmed?: {
    correct: boolean;
    confirmedAt: string;
    confirmedBy?: string;
  };
}

export interface VerificationQuery {
  sessionId?: string;
  type?: StoredVerification["type"];
  passed?: boolean;
  confidence?: "high" | "medium" | "low";
  tags?: string[];
  since?: Date;
  until?: Date;
  limit?: number;
  offset?: number;
}

export interface VerificationStats {
  total: number;
  passed: number;
  failed: number;
  byConfidence: {
    high: number;
    medium: number;
    low: number;
  };
  byType: Record<string, number>;
  confirmedCorrect: number;
  confirmedIncorrect: number;
  unconfirmed: number;
}

// ============================================================================
// Store Implementation
// ============================================================================

export class VerificationStore {
  private static instance: VerificationStore;
  private basePath: string;
  private initialized: boolean = false;

  private constructor() {
    this.basePath = path.join(Global.Path.data, "verifications");
  }

  static getInstance(): VerificationStore {
    if (!VerificationStore.instance) {
      VerificationStore.instance = new VerificationStore();
    }
    return VerificationStore.instance;
  }

  async initialize(): Promise<void> {
    if (this.initialized) return;
    
    try {
      await fs.mkdir(this.basePath, { recursive: true });
      
      // Create subdirectories
      await fs.mkdir(path.join(this.basePath, "by-session"), { recursive: true });
      await fs.mkdir(path.join(this.basePath, "by-type"), { recursive: true });
      await fs.mkdir(path.join(this.basePath, "certificates"), { recursive: true });
      
      this.initialized = true;
      log.info("Verification store initialized", { path: this.basePath });
    } catch (error) {
      log.error("Failed to initialize verification store", { error });
      throw error;
    }
  }

  /**
   * Store a verification result
   */
  async store(verification: StoredVerification): Promise<void> {
    await this.initialize();

    try {
      // Store main record
      const recordPath = path.join(
        this.basePath,
        "certificates",
        `${verification.id}.json`
      );
      await fs.writeFile(
        recordPath,
        JSON.stringify(verification, null, 2),
        "utf-8"
      );

      // Create session symlink/index
      await this.indexBySession(verification);
      
      // Create type index
      await this.indexByType(verification);

      log.debug("Stored verification", {
        id: verification.id,
        sessionId: verification.sessionId,
        type: verification.type,
        passed: verification.result.passed,
      });
    } catch (error) {
      log.error("Failed to store verification", { error, id: verification.id });
      throw error;
    }
  }

  /**
   * Retrieve a verification by ID
   */
  async get(id: string): Promise<StoredVerification | null> {
    await this.initialize();

    try {
      const recordPath = path.join(this.basePath, "certificates", `${id}.json`);
      const content = await fs.readFile(recordPath, "utf-8");
      return JSON.parse(content) as StoredVerification;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") {
        return null;
      }
      throw error;
    }
  }

  /**
   * Query verifications
   */
  async query(query: VerificationQuery): Promise<StoredVerification[]> {
    await this.initialize();

    const results: StoredVerification[] = [];
    const certificatesPath = path.join(this.basePath, "certificates");

    try {
      const files = await fs.readdir(certificatesPath);
      
      for (const file of files) {
        if (!file.endsWith(".json")) continue;

        const content = await fs.readFile(
          path.join(certificatesPath, file),
          "utf-8"
        );
        const verification = JSON.parse(content) as StoredVerification;

        // Apply filters
        if (query.sessionId && verification.sessionId !== query.sessionId) continue;
        if (query.type && verification.type !== query.type) continue;
        if (query.passed !== undefined && verification.result.passed !== query.passed) continue;
        if (query.confidence && verification.result.confidence !== query.confidence) continue;
        if (query.tags && !query.tags.every(t => verification.tags?.includes(t))) continue;
        
        const timestamp = new Date(verification.timestamp);
        if (query.since && timestamp < query.since) continue;
        if (query.until && timestamp > query.until) continue;

        results.push(verification);
      }

      // Sort by timestamp descending
      results.sort((a, b) => 
        new Date(b.timestamp).getTime() - new Date(a.timestamp).getTime()
      );

      // Apply pagination
      const offset = query.offset || 0;
      const limit = query.limit || results.length;
      return results.slice(offset, offset + limit);
    } catch (error) {
      log.error("Failed to query verifications", { error });
      return [];
    }
  }

  /**
   * Get statistics about stored verifications
   */
  async getStats(): Promise<VerificationStats> {
    await this.initialize();

    const all = await this.query({});
    
    const stats: VerificationStats = {
      total: all.length,
      passed: all.filter(v => v.result.passed).length,
      failed: all.filter(v => !v.result.passed).length,
      byConfidence: {
        high: all.filter(v => v.result.confidence === "high").length,
        medium: all.filter(v => v.result.confidence === "medium").length,
        low: all.filter(v => v.result.confidence === "low").length,
      },
      byType: {},
      confirmedCorrect: all.filter(v => v.confirmed?.correct === true).length,
      confirmedIncorrect: all.filter(v => v.confirmed?.correct === false).length,
      unconfirmed: all.filter(v => v.confirmed === undefined).length,
    };

    // Count by type
    for (const v of all) {
      stats.byType[v.type] = (stats.byType[v.type] || 0) + 1;
    }

    return stats;
  }

  /**
   * Confirm whether a verification was correct (ground truth feedback)
   */
  async confirm(
    id: string, 
    correct: boolean, 
    confirmedBy?: string
  ): Promise<void> {
    const verification = await this.get(id);
    if (!verification) {
      throw new Error(`Verification ${id} not found`);
    }

    verification.confirmed = {
      correct,
      confirmedAt: new Date().toISOString(),
      confirmedBy,
    };

    await this.store(verification);
    
    log.info("Verification confirmed", {
      id,
      correct,
      confirmedBy,
    });
  }

  /**
   * Delete a verification
   */
  async delete(id: string): Promise<void> {
    await this.initialize();

    try {
      const recordPath = path.join(this.basePath, "certificates", `${id}.json`);
      await fs.unlink(recordPath);
      
      // Note: Indexes will be stale, but that's acceptable for deletion
      log.debug("Deleted verification", { id });
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") {
        throw error;
      }
    }
  }

  // ========================================================================
  // Private Helpers
  // ========================================================================

  private async indexBySession(verification: StoredVerification): Promise<void> {
    const sessionDir = path.join(this.basePath, "by-session", verification.sessionId);
    await fs.mkdir(sessionDir, { recursive: true });
    
    const indexPath = path.join(sessionDir, "index.json");
    let index: string[] = [];
    
    try {
      const content = await fs.readFile(indexPath, "utf-8");
      index = JSON.parse(content);
    } catch {
      // File doesn't exist, start fresh
    }
    
    if (!index.includes(verification.id)) {
      index.push(verification.id);
      await fs.writeFile(indexPath, JSON.stringify(index, null, 2));
    }
  }

  private async indexByType(verification: StoredVerification): Promise<void> {
    const typeDir = path.join(this.basePath, "by-type", verification.type);
    await fs.mkdir(typeDir, { recursive: true });
    
    const indexPath = path.join(typeDir, "index.json");
    let index: string[] = [];
    
    try {
      const content = await fs.readFile(indexPath, "utf-8");
      index = JSON.parse(content);
    } catch {
      // File doesn't exist, start fresh
    }
    
    if (!index.includes(verification.id)) {
      index.push(verification.id);
      await fs.writeFile(indexPath, JSON.stringify(index, null, 2));
    }
  }
}

// ============================================================================
// Convenience Functions
// ============================================================================

export async function storeVerification(
  result: OrchestratedVerificationResult,
  sessionId: string,
  options?: {
    type?: StoredVerification["type"];
    artifacts?: StoredVerification["artifacts"];
    tags?: string[];
  }
): Promise<string> {
  const store = VerificationStore.getInstance();
  
  if (!result.certificate) {
    throw new Error("Cannot store verification without certificate");
  }

  const id = `vrf_${Date.now()}_${Math.random().toString(36).substr(2, 9)}`;
  
  const stored: StoredVerification = {
    id,
    sessionId,
    timestamp: new Date().toISOString(),
    type: options?.type || "general",
    certificate: result.certificate,
    result: {
      passed: result.passed,
      confidence: result.confidence,
      methodsUsed: result.methodsUsed,
    },
    artifacts: options?.artifacts,
    tags: options?.tags,
  };

  await store.store(stored);
  return id;
}

export async function getVerification(id: string): Promise<StoredVerification | null> {
  return VerificationStore.getInstance().get(id);
}

export async function queryVerifications(
  query: VerificationQuery
): Promise<StoredVerification[]> {
  return VerificationStore.getInstance().query(query);
}

export async function getVerificationStats(): Promise<VerificationStats> {
  return VerificationStore.getInstance().getStats();
}

export async function confirmVerification(
  id: string,
  correct: boolean,
  confirmedBy?: string
): Promise<void> {
  return VerificationStore.getInstance().confirm(id, correct, confirmedBy);
}
