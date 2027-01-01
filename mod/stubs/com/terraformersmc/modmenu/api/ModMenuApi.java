package com.terraformersmc.modmenu.api;

/** Kun navnene fra Mod Menu, så vores kode kan oversættes. Kommer ikke med i modden. */
public interface ModMenuApi { default ConfigScreenFactory<?> getModConfigScreenFactory() { return null; } }
