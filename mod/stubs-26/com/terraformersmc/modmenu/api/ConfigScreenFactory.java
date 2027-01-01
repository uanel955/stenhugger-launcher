package com.terraformersmc.modmenu.api;

/** Kun navnene fra Mod Menu, så vores kode kan oversættes. Kommer ikke med i modden. */
public interface ConfigScreenFactory<S extends net.minecraft.client.gui.screens.Screen> { S create(net.minecraft.client.gui.screens.Screen parent); }
